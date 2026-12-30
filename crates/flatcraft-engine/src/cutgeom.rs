//! Cut geometry of an object per cut mode (`CutMode`): centre lines, fill
//! edges and stroke outlines, in mat millimetres.
//!
//! Stroke outlines come from kurbo's stroker, run on the placed path with
//! the placed width, so the width scales with the object. kurbo's outline
//! is meant for non-zero filling: it overlaps itself at inner corners and
//! where a path crosses itself. So the outline is flattened and united with
//! itself (i_overlay, non-zero rule); what is left are the real edges of the
//! painted area, with real counters kept as holes. A filled path with an
//! outline stroke is cut along the edge of fill united with stroke. A
//! subpath whose fill is hidden under its thin stroke is cut as a line.
//! In all lines and object outlines every boolean stays inside one path of
//! one object. Merged outline and visible outline look across objects and
//! paths; they are worked out for the whole document in [`cross`].
//!
//! Error budget per cut path (tolerance `t`, the plotter's flatten
//! tolerance, default 0.01 mm): stroker `t/4` plus flattening `t/4`, or
//! flattening `t/2` for fills, so the shape is within `t/2` before the
//! booleans. The booleans work on a fixed-point grid far below that (about
//! 1e-7 mm for 100 mm). The pipeline then flattens the straight lines
//! without error, but its cleaning merges nearly collinear points within
//! up to `t`. Worst case about `1.5 t` (0.015 mm by default), below the
//! 0.05 mm plotter step.
//!
//! Traced raster images are fills, so in object outlines they go through
//! the fill boolean too; for their simple outlines this only normalises
//! direction and start point.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::Arc;

use flatcraft_core::document::{
    CutMode, CutOptions, KeepMode, Object, ObjectId, StepId, StrokeMode,
};
use flatcraft_core::geometry::{Cap, CutPath, FillRule, Join, Paint};
use flatcraft_core::transform::Transform;
use i_overlay::core::fill_rule::FillRule as OverlayFill;
use i_overlay::core::overlay_rule::OverlayRule;
use i_overlay::core::solver::Solver;
use i_overlay::float::overlay::{FloatOverlay, OverlayOptions};
use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Stroke, StrokeOpts, Vec2};

use crate::job::{JobInput, JobObject};
use crate::line_styles::RingStyles;
use crate::recent::Recent;
use crate::shape_pack::Outline;
use flatcraft_core::document::Document;
use flatcraft_core::line_style::LineStyle;

/// Smallest tolerance used for stroking and flattening, mm. Guards the
/// stroker against a zero or broken profile value; the pipeline refuses
/// such a profile anyway.
const MIN_TOLERANCE_MM: f64 = 1e-4;

/// Subpath ends closer than this count as closed (the pipeline's join
/// tolerance), mm.
pub const CLOSE_TOLERANCE_MM: f64 = 0.01;

/// The least reach of the spine helpers of a closed hairline ([`spine_checked`],
/// [`hairline_ends`], [`ring_samples`]), mm: two plotter steps of 0.05 mm.
/// Which closed lines are hairlines is decided by [`hairline_mm`], from the
/// minimum feature size; a wider band than twice this reach (a blade
/// offset over 0.4 mm) takes a reach of half its width ([`spine_reach`]).
pub const HAIRLINE_MM: f64 = 0.1;

/// The reach of the spine helpers for a band narrower than `band` mm (a
/// hairline, a neck, a sliver): [`HAIRLINE_MM`], or half the band when
/// that is more, so the two sides of any such band lie within two reaches.
pub(crate) fn spine_reach(band: f64) -> f64 {
    if band.is_finite() {
        HAIRLINE_MM.max(band / 2.0)
    } else {
        HAIRLINE_MM
    }
}

/// Stroker tolerance for bounds of the cut geometry, mm (the default
/// flatten tolerance).
pub const BOUNDS_TOLERANCE_MM: f64 = 0.01;

/// The Auto stroke threshold of `options` for a knife whose narrowest
/// feature is `min_width_mm`: the object's own, or the minimum feature
/// size of that blade when it follows the blade (the default). A broken
/// or zero `min_width_mm` stands for the default 0.25 mm blade.
pub fn auto_threshold_mm(options: &CutOptions, min_width_mm: f64) -> f64 {
    options.threshold_or(crate::report::min_feature_mm(
        min_width_mm / crate::report::MIN_WIDTH_BLADE_OFFSETS,
    ))
}

/// `options` with its Auto threshold worked out for the knife
/// (see [`auto_threshold_mm`]), so nothing below needs the knife for it.
fn for_knife(options: &CutOptions, min_width_mm: f64) -> CutOptions {
    CutOptions {
        auto_threshold_mm: Some(auto_threshold_mm(options, min_width_mm)),
        ..*options
    }
}

/// A flattened closed contour (or an open polyline), mat mm.
pub type Contour = Vec<[f64; 2]>;

mod bridges;
pub(crate) mod cross;
pub mod dashes;
pub(crate) mod hairs;
pub use cross::painted_area;
pub(crate) use cross::{painted, would_weld};

/// One cut path of an object, in mat mm: what the job, the export, the
/// report and the window read. `source` is the index of the object's
/// source path it came from (`None` for a path made of several source
/// paths, such as a welded outline), `label` that path's label. Listing
/// notes and labels come from here, never from a piece's index.
/// `dash` marks one dash of a fold, tear-off or dashed line: it is cut, but
/// it holds the material together, so the checks that look for what
/// comes apart read it as no cut.
#[derive(Debug, Clone, PartialEq)]
pub struct CutPiece {
    pub source: Option<usize>,
    pub label: Option<String>,
    pub path: BezPath,
    pub dash: bool,
}

/// One line of an object that is not cut solid, in mat mm: the edge of a
/// filled subpath, or the centre line of a stroked one, flattened. `source`
/// and `label` are as for [`CutPiece`]; `ring` is the base ring it is
/// (`None` for a line the cross-object modes made).
#[derive(Debug, Clone, PartialEq)]
pub struct StyledLine {
    pub source: Option<usize>,
    pub label: Option<String>,
    pub ring: Option<usize>,
    pub style: LineStyle,
    pub path: BezPath,
}

/// What an object's cut left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PieceFacts {
    /// Filled source paths without stroke that give nothing to cut: no
    /// area, or thinner than the cut tolerance. Paths left out only as
    /// slivers are counted in `slivers` instead.
    pub no_area: usize,
    /// Filled shapes dropped as slivers (see [`fill_edges`]).
    pub slivers: usize,
    /// Shapes that lose a thin bridge between their wide parts, one of the
    /// `slivers`: they come out as several pieces, unless a bridge of the
    /// person's or another object holds them together.
    pub fell_apart: usize,
    /// Necks the weld of a merged outline made: places where parts of
    /// different paths meet only along a strip thinner than the knife's
    /// narrowest feature, with no stroke on it. The strip is not cut, so
    /// the parts come out as separate pieces. The person drew no sliver
    /// there, so these are not counted in `slivers`.
    pub weld_necks: usize,
}

/// Everything an object's own cut depends on. The geometry `Arc` is held,
/// so its address cannot be reused by other geometry while the key names
/// it.
#[derive(Debug, Clone)]
struct PieceKey {
    geometry: Arc<Vec<CutPath>>,
    transform: Transform,
    local_bounds: Rect,
    cut: CutOptions,
    name: String,
    /// The points and width of a bridge: a change of the width alone
    /// changes its cut.
    bridge: Option<crate::bridge::BridgeKey>,
    /// The style of each line: a change of a style alone changes its cut.
    styles: Option<Arc<RingStyles>>,
}

impl PieceKey {
    fn of(o: &JobObject) -> Self {
        Self {
            geometry: o.geometry.clone(),
            transform: o.transform,
            local_bounds: o.local_bounds,
            cut: o.cut,
            name: o.name.clone(),
            bridge: o.bridge.as_ref().map(|b| b.key.clone()),
            styles: o.line_styles.clone(),
        }
    }

    fn fits(&self, o: &JobObject) -> bool {
        Arc::ptr_eq(&self.geometry, &o.geometry)
            && self.transform == o.transform
            && self.local_bounds == o.local_bounds
            && self.cut == o.cut
            && self.name == o.name
            && self.bridge.as_ref() == o.bridge.as_ref().map(|b| &b.key)
            && same_styles(self.styles.as_ref(), o.line_styles.as_ref())
    }
}

/// True if two resolved styles are the same: the same `Arc`, or equal.
pub(crate) fn same_styles(a: Option<&Arc<RingStyles>>, b: Option<&Arc<RingStyles>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        _ => false,
    }
}

/// What the cross-object modes read of an object besides its own cut:
/// whether it is shown and cut, and what is kept of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Flags {
    visible: bool,
    cut_enabled: bool,
    keep: KeepMode,
    /// The objects of one step are cut together, never with another
    /// step's.
    step: StepId,
}

impl Flags {
    fn of(o: &JobObject) -> Self {
        Self {
            visible: o.visible,
            cut_enabled: o.cut_enabled,
            keep: o.keep,
            step: o.step,
        }
    }
}

/// The first layer of the cut geometry: what one object gives on its own,
/// kept per object while its [`PieceKey`] fits. For the cross-object modes
/// these are the object's pieces as if it were alone; the second layer
/// ([`cross::apply`]) works out the final pieces from them on every build.
#[derive(Debug, Clone)]
pub(crate) struct Solo {
    key: PieceKey,
    pieces: Arc<Vec<CutPiece>>,
    facts: PieceFacts,
    bounds: Option<Rect>,
    /// True if a visible outline left out what its own later paths cover.
    clipped: bool,
    /// The painted parts of each source path, worked out the first time a
    /// cross-object mode asks (shared by every build that keeps this solo).
    painted: Arc<std::sync::OnceLock<Vec<cross::Painted>>>,
    /// The lines that are not cut solid, left out of `pieces`: the dash
    /// layer ([`dashes::apply`]) cuts them.
    pub(crate) styled: Arc<Vec<StyledLine>>,
    /// The dashes of `styled`, laid out the first time the dash layer asks
    /// (shared by every build that keeps this solo).
    pub(crate) dashes: Arc<std::sync::OnceLock<Arc<dashes::Laid>>>,
}

impl Solo {
    fn cut(o: &JobObject, tol: f64, min_width_mm: f64) -> Self {
        #[cfg(test)]
        {
            tests::OBJECT_CUTS.with(|n| n.set(n.get() + 1));
            crate::report::tests::slow_step("cut");
        }
        if let Some(b) = &o.bridge {
            // A bridge cuts nothing of its own: it changes the cuts of the
            // shapes under it (`bridges::apply`). Its box is its band's.
            return Self {
                key: PieceKey::of(o),
                pieces: Arc::default(),
                facts: PieceFacts::default(),
                bounds: crate::bridge::span::band_box(
                    &crate::bridge::placed_points_of(o),
                    b.key.width_mm,
                ),
                clipped: false,
                painted: Default::default(),
                styled: Arc::default(),
                dashes: Default::default(),
            };
        }
        let affine = o.transform.affine(o.local_bounds);
        let (pieces, facts, mut bounds, clipped, styled) =
            styled_pieces(o, &o.cut, affine, tol, min_width_mm);
        // A line that is cut at all counts for the box; a None line does
        // not.
        for l in styled.iter().filter(|l| l.style != LineStyle::None) {
            if flatcraft_core::geometry::has_segments(&l.path) {
                let b = l.path.bounding_box();
                bounds = Some(bounds.map_or(b, |a| a.union(b)));
            }
        }
        Self {
            key: PieceKey::of(o),
            pieces: Arc::new(pieces),
            facts,
            bounds,
            clipped,
            painted: Default::default(),
            styled: Arc::new(styled),
            dashes: Default::default(),
        }
    }

    /// The painted parts of each source path of `o` (whose key this is).
    pub(crate) fn painted(&self, o: &JobObject, tol: f64, min_width_mm: f64) -> &[cross::Painted] {
        self.painted.get_or_init(|| {
            let affine = o.transform.affine(o.local_bounds);
            o.geometry
                .iter()
                .map(|p| cross::painted(p, &o.cut, affine, tol, min_width_mm))
                .collect()
        })
    }
}

/// The cut geometry of a whole document: the pieces of every object
/// (hidden and skipped ones too, which the report checks), what each cut
/// left out, and the warnings about it in document order. Built by
/// [`document_cut_geometry`] and cached per document
/// (`DocState::cut_geometry`); the job, the export, the report and the
/// window all read this one copy.
///
/// Objects in a cross-object mode ([`CutMode::is_cross_object`]) are cut
/// together, see [`cross`]: a welded group's pieces all belong to its
/// backmost object (`merged_into` names it for the others, which have no
/// pieces), and a visible outline leaves out what objects in front cover
/// (`covered` lists the objects with nothing left).
#[derive(Debug, Clone, Default)]
pub struct CutGeometry {
    pub per_object: BTreeMap<ObjectId, Arc<Vec<CutPiece>>>,
    pub facts: BTreeMap<ObjectId, PieceFacts>,
    /// The box of what is cut of each object (see [`path_box`]): slivers
    /// that are not cut never count. Every check that measures an object
    /// reads it here. For the cross-object modes it is the box of the
    /// object's own outlines, which holds every piece it keeps; a welded
    /// group's backmost object holds the box of the whole weld as well.
    pub bounds: BTreeMap<ObjectId, Option<Rect>>,
    pub warnings: Vec<String>,
    /// The flatten tolerance it was built with, mm.
    pub tolerance_mm: f64,
    /// The minimum feature width it was built with, mm.
    pub min_width_mm: f64,
    /// Objects welded into another object's merged outline: the object
    /// that holds the pieces (the backmost of the group).
    pub merged_into: BTreeMap<ObjectId, ObjectId>,
    /// Objects in visible outline whose every outline is covered by
    /// objects in front of them, so nothing of them is cut.
    pub covered: std::collections::BTreeSet<ObjectId>,
    /// The outline of what is seen of each shown, cut object in visible
    /// outline whose pieces were clipped (see [`CutGeometry::kept_regions`]).
    pub regions: BTreeMap<ObjectId, Arc<Vec<Contour>>>,
    /// What is seen of each clipped object in visible outline, shape by
    /// shape: its mean width (mm) and its box. The report warns about seen
    /// strips too thin to cut cleanly.
    pub seen_shapes: BTreeMap<ObjectId, Vec<(f64, Option<Rect>)>>,
    /// The lines of each object that has any that are not cut: its None
    /// lines, and its fold, tear-off and dashed lines too short for one
    /// dash (those keep their own style, so they are told from None
    /// lines). Drawn faint and dotted, never cut or exported.
    pub uncut: BTreeMap<ObjectId, Arc<Vec<StyledLine>>>,
    /// The objects with a dashed line that has too many dashes, so it is cut
    /// whole.
    pub whole: BTreeMap<ObjectId, dashes::Whole>,
    /// The final pieces of each object in a cross-object mode whose own
    /// style is not Cut, as its styled lines ([`dashes::take_wholes`]):
    /// they depend on the other objects, so the dash layer lays them out
    /// on every build and takes them from here.
    wholes: BTreeMap<ObjectId, Arc<Vec<StyledLine>>>,
    solo: BTreeMap<ObjectId, Solo>,
    /// Object ids in document order, with what the cross-object modes
    /// read of them.
    order: Vec<(ObjectId, Flags)>,
    /// True if an object is in a cross-object mode: then the flags count.
    cross: bool,
    /// What the bridges did (`bridges::apply`); `None` without a bridge.
    pub bridges: Option<Arc<crate::bridge::span::Layer>>,
    /// True if an object is a bridge: then the flags count too, since a
    /// bridge reads what is kept of the objects under it.
    bridged: bool,
    /// The waste of the cut before any bridge, worked out the first time
    /// it is asked for (see [`CutGeometry::waste_now`]), with the flags of
    /// the objects it was worked out for.
    waste: Arc<std::sync::OnceLock<(Vec<Flags>, Arc<crate::bridge::span::Waste>)>>,
    /// The geometry of each step on its own, in the order the steps first
    /// appear, when the objects are of several steps: this geometry is
    /// their union. Empty for the objects of one step.
    parts: Vec<Arc<CutGeometry>>,
}

impl CutGeometry {
    /// The pieces of object `id` (empty for an unknown id).
    pub fn pieces(&self, id: ObjectId) -> &[CutPiece] {
        self.per_object.get(&id).map_or(&[], |p| p.as_slice())
    }

    /// What `o` cut on its own with `options` gives and leaves out, as
    /// [`object_pieces`] would work it out again: before other objects,
    /// bridges and dashes. `None` when it was built for other options; a
    /// threshold that follows the blade is the same as its value.
    pub(crate) fn alone(
        &self,
        o: &JobObject,
        options: &CutOptions,
    ) -> Option<(Arc<Vec<CutPiece>>, PieceFacts)> {
        let solo = self.solo.get(&o.id).filter(|s| s.key.fits(o))?;
        let knife = |c: &CutOptions| for_knife(c, self.min_width_mm);
        (knife(options) == knife(&o.cut)).then(|| (solo.pieces.clone(), solo.facts))
    }

    /// The box of what is cut of object `id`.
    pub fn bounds(&self, id: ObjectId) -> Option<Rect> {
        self.bounds.get(&id).copied().flatten()
    }

    /// What the cut of object `id` left out.
    pub fn facts(&self, id: ObjectId) -> PieceFacts {
        self.facts.get(&id).copied().unwrap_or_default()
    }

    /// The kept-material outlines of the objects `wanted` says are cut:
    /// a clipped visible outline is no ring, so the plan reads what is
    /// seen of it as its rings (see
    /// `flatcraft_path::KeptMaterial::from_toolpaths_and_regions`).
    pub fn kept_regions(&self, wanted: impl Fn(ObjectId) -> bool) -> flatcraft_path::Regions {
        self.regions
            .iter()
            .filter(|(id, _)| wanted(**id))
            .map(|(id, rings)| {
                let rings = rings
                    .iter()
                    .map(|c| c.iter().map(|p| Point::new(p[0], p[1])).collect())
                    .collect();
                (*id, rings)
            })
            .collect()
    }

    /// True if this is the geometry of exactly `objects` (same ids in the
    /// same order, each with the same geometry `Arc`, placement, cut
    /// options and name, and, when an object is in a cross-object mode,
    /// the same visibility, cut flag and keep mode) at this tolerance and
    /// width. Cheap: nothing is walked but the list.
    pub fn is_for(&self, objects: &[JobObject], tolerance_mm: f64, min_width_mm: f64) -> bool {
        same_f64(self.tolerance_mm, tolerance_mm)
            && same_f64(self.min_width_mm, min_width_mm)
            && self.order.len() == objects.len()
            && self.order.iter().zip(objects).all(|((id, flags), o)| {
                *id == o.id
                    && self.solo.get(id).is_some_and(|s| s.key.fits(o))
                    && (!(self.cross || self.bridged) || *flags == Flags::of(o))
            })
    }

    /// True if this is the geometry of `objects` but for where their
    /// bridges are: the same ids in the same order, each shown, cut and
    /// kept as it was, every object that is not a bridge unchanged, at
    /// this tolerance and width. Then [`CutGeometry::waste_now`] of
    /// `objects` is the waste they make, since no bridge counts for it.
    pub fn same_except_bridges(
        &self,
        objects: &[JobObject],
        tolerance_mm: f64,
        min_width_mm: f64,
    ) -> bool {
        same_f64(self.tolerance_mm, tolerance_mm)
            && same_f64(self.min_width_mm, min_width_mm)
            && self.order.len() == objects.len()
            && self.order.iter().zip(objects).all(|((id, flags), o)| {
                *id == o.id
                    && *flags == Flags::of(o)
                    && self.solo.get(id).is_some_and(|s| {
                        if o.bridge.is_some() {
                            s.key.bridge.is_some()
                        } else {
                            s.key.fits(o)
                        }
                    })
            })
    }

    /// The waste of this cut before any bridge, built from its pieces the
    /// first time it is asked for, then kept. `objects` are the objects it
    /// was built from. The bridge layer fills it before it changes a
    /// piece, so it is always the waste of the unbridged cut. Without a
    /// bridge or a cross-object mode this geometry also serves objects
    /// whose visibility, cut flag or keep mode changed since; their waste
    /// is worked out afresh and not kept.
    pub fn waste_now(&self, objects: &[JobObject]) -> Arc<crate::bridge::span::Waste> {
        let flags: Vec<Flags> = objects.iter().map(Flags::of).collect();
        let (kept_for, waste) = self.waste.get_or_init(|| {
            (
                flags.clone(),
                Arc::new(crate::bridge::span::Waste::of(objects, self)),
            )
        });
        if *kept_for == flags {
            waste.clone()
        } else {
            Arc::new(crate::bridge::span::Waste::of(objects, self))
        }
    }

    /// The geometry of the objects of one step, when this is the geometry
    /// of several steps and one of them is exactly `objects` (see
    /// [`CutGeometry::is_for`]).
    pub fn part_for(
        &self,
        objects: &[JobObject],
        tolerance_mm: f64,
        min_width_mm: f64,
    ) -> Option<Arc<CutGeometry>> {
        self.parts
            .iter()
            .find(|p| p.is_for(objects, tolerance_mm, min_width_mm))
            .cloned()
    }

    /// This cut `by` further, as the cut of `objects`: the same objects,
    /// moved. Nothing is worked out again, since a boolean rounds in
    /// another way at another place: a weld, a covering or a bridge that
    /// only just holds could come out differently there.
    ///
    /// Only the waste for a new bridge stays behind: it is asked of a
    /// document's own cut, never of a moved one.
    pub(crate) fn moved(&self, objects: &[JobObject], by: Vec2) -> CutGeometry {
        let to = Affine::translate(by);
        let rings = |r: &[Contour]| -> Vec<Contour> {
            r.iter()
                .map(|c| c.iter().map(|p| [p[0] + by.x, p[1] + by.y]).collect())
                .collect()
        };
        let pieces = |p: &Arc<Vec<CutPiece>>| {
            let moved = p.iter().map(|p| CutPiece {
                path: to * &p.path,
                ..p.clone()
            });
            Arc::new(moved.collect::<Vec<_>>())
        };
        let lines = |l: &Arc<Vec<StyledLine>>| {
            let moved = l.iter().map(|l| StyledLine {
                path: to * &l.path,
                ..l.clone()
            });
            Arc::new(moved.collect::<Vec<_>>())
        };
        let solo = objects.iter().filter_map(|o| {
            let s = self.solo.get(&o.id)?;
            let moved = Solo {
                key: PieceKey::of(o),
                pieces: pieces(&s.pieces),
                facts: s.facts,
                bounds: s.bounds.map(|b| b + by),
                clipped: s.clipped,
                painted: Default::default(),
                styled: lines(&s.styled),
                dashes: Default::default(),
            };
            Some((o.id, moved))
        });
        let bridges = self.bridges.as_deref().map(|layer| {
            let mut layer = layer.clone();
            for b in layer.per_bridge.values_mut() {
                b.band = rings(&b.band);
                for s in &mut b.spans {
                    s.area = rings(&s.area);
                }
            }
            Arc::new(layer)
        });
        CutGeometry {
            per_object: self
                .per_object
                .iter()
                .map(|(id, p)| (*id, pieces(p)))
                .collect(),
            facts: self.facts.clone(),
            bounds: self
                .bounds
                .iter()
                .map(|(id, b)| (*id, b.map(|b| b + by)))
                .collect(),
            warnings: self.warnings.clone(),
            tolerance_mm: self.tolerance_mm,
            min_width_mm: self.min_width_mm,
            merged_into: self.merged_into.clone(),
            covered: self.covered.clone(),
            regions: self
                .regions
                .iter()
                .map(|(id, r)| (*id, Arc::new(rings(r))))
                .collect(),
            seen_shapes: self
                .seen_shapes
                .iter()
                .map(|(id, seen)| {
                    let seen = seen.iter().map(|(w, b)| (*w, b.map(|b| b + by)));
                    (*id, seen.collect())
                })
                .collect(),
            uncut: self.uncut.iter().map(|(id, l)| (*id, lines(l))).collect(),
            whole: self.whole.clone(),
            wholes: self.wholes.iter().map(|(id, l)| (*id, lines(l))).collect(),
            solo: solo.collect(),
            order: self.order.clone(),
            cross: self.cross,
            bridges,
            bridged: self.bridged,
            waste: Default::default(),
            parts: self
                .parts
                .iter()
                .map(|p| Arc::new(p.moved(objects, by)))
                .collect(),
        }
    }

    /// The keep mode object `id` was built with, `None` for an unknown id.
    pub(crate) fn keep_of(&self, id: ObjectId) -> Option<KeepMode> {
        self.order
            .iter()
            .find(|(o, _)| *o == id)
            .map(|(_, flags)| flags.keep)
    }
}

fn same_f64(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}

/// The cut geometry of `doc` at the flatten tolerance `tol` and the
/// minimum feature width `min_width_mm`: the document-level entry.
pub fn document_cut_geometry(doc: &Document, tol: f64, min_width_mm: f64) -> CutGeometry {
    let objects = JobInput::objects_of(doc);
    (*objects_cut_geometry(&objects, tol, min_width_mm, None)).clone()
}

/// The cut geometry of `objects`. `previous` is an earlier build: when it
/// is for exactly these objects it is returned as it is, else what every
/// object gives on its own is taken over from it while the object is
/// unchanged, and only the others are cut again. The cross-object modes
/// are then worked out again from those, over the whole list, so a change
/// to one object always reaches the objects that depend on it. A stale
/// `previous` costs nothing but time and can never give a wrong piece.
pub fn objects_cut_geometry(
    objects: &[JobObject],
    tol: f64,
    min_width_mm: f64,
    previous: Option<&Arc<CutGeometry>>,
) -> Arc<CutGeometry> {
    objects_cut_geometry_until(objects, tol, min_width_mm, previous, &|| false)
        .expect("a build that is never stopped ends")
}

/// [`objects_cut_geometry`] that gives up when `stop` says so: it asks
/// before each object's own cut, and before each weld and each visible
/// outline of the cross-object modes. `None` if it stopped.
///
/// Objects of several steps are cut step by step: the cross-object modes
/// and the bridges of one step never reach the objects of another, and
/// the geometry is the union of the steps' own (see
/// [`CutGeometry::part_for`]). The objects of one step are cut as one.
pub fn objects_cut_geometry_until(
    objects: &[JobObject],
    tol: f64,
    min_width_mm: f64,
    previous: Option<&Arc<CutGeometry>>,
    stop: &dyn Fn() -> bool,
) -> Option<Arc<CutGeometry>> {
    if let Some(p) = previous
        && p.is_for(objects, tol, min_width_mm)
    {
        return Some(p.clone());
    }
    if let Some(part) = previous.and_then(|p| p.part_for(objects, tol, min_width_mm)) {
        return Some(part);
    }
    let mut steps: Vec<StepId> = Vec::new();
    for o in objects {
        if !steps.contains(&o.step) {
            steps.push(o.step);
        }
    }
    if steps.len() > 1 {
        let mut parts = Vec::with_capacity(steps.len());
        for step in steps {
            let own: Vec<JobObject> = objects.iter().filter(|o| o.step == step).cloned().collect();
            parts.push(one_step_cut_geometry(
                &own,
                tol,
                min_width_mm,
                previous,
                stop,
            )?);
        }
        return Some(Arc::new(union_of(objects, parts, tol, min_width_mm)));
    }
    one_step_cut_geometry(objects, tol, min_width_mm, previous, stop)
}

/// The union of `parts`, the geometry of each step of `objects` on its
/// own, as the geometry of `objects`.
fn union_of(
    objects: &[JobObject],
    parts: Vec<Arc<CutGeometry>>,
    tol: f64,
    min_width_mm: f64,
) -> CutGeometry {
    let mut out = CutGeometry {
        tolerance_mm: tol,
        min_width_mm,
        ..CutGeometry::default()
    };
    let mut layer: Option<crate::bridge::span::Layer> = None;
    for p in &parts {
        out.per_object
            .extend(p.per_object.iter().map(|(k, v)| (*k, v.clone())));
        out.facts.extend(p.facts.iter().map(|(k, v)| (*k, *v)));
        out.bounds.extend(p.bounds.iter().map(|(k, v)| (*k, *v)));
        out.merged_into
            .extend(p.merged_into.iter().map(|(k, v)| (*k, *v)));
        out.covered.extend(p.covered.iter().copied());
        out.regions
            .extend(p.regions.iter().map(|(k, v)| (*k, v.clone())));
        out.seen_shapes
            .extend(p.seen_shapes.iter().map(|(k, v)| (*k, v.clone())));
        out.uncut
            .extend(p.uncut.iter().map(|(k, v)| (*k, v.clone())));
        out.whole
            .extend(p.whole.iter().map(|(k, v)| (*k, v.clone())));
        out.solo.extend(p.solo.iter().map(|(k, v)| (*k, v.clone())));
        out.cross |= p.cross;
        out.bridged |= p.bridged;
        if let Some(b) = &p.bridges {
            layer
                .get_or_insert_with(Default::default)
                .per_bridge
                .extend(b.per_bridge.iter().map(|(k, v)| (*k, v.clone())));
        }
    }
    out.bridges = layer.map(Arc::new);
    out.order = objects.iter().map(|o| (o.id, Flags::of(o))).collect();
    for o in objects {
        let facts = out.facts(o.id);
        if facts.slivers > 0 {
            out.warnings
                .push(sliver_warning(&o.name, facts, min_width_mm));
        }
        if let Some(whole) = out.whole.get(&o.id) {
            out.warnings.push(whole_warning(&o.name, whole.lines));
        }
    }
    out.parts = parts;
    out
}

/// [`objects_cut_geometry_until`] of objects that are all of one step.
fn one_step_cut_geometry(
    objects: &[JobObject],
    tol: f64,
    min_width_mm: f64,
    previous: Option<&Arc<CutGeometry>>,
    stop: &dyn Fn() -> bool,
) -> Option<Arc<CutGeometry>> {
    if let Some(p) = previous
        && p.is_for(objects, tol, min_width_mm)
    {
        return Some(p.clone());
    }
    if let Some(part) = previous.and_then(|p| p.part_for(objects, tol, min_width_mm)) {
        return Some(part);
    }
    let reuse = previous
        .filter(|p| same_f64(p.tolerance_mm, tol) && same_f64(p.min_width_mm, min_width_mm));
    let mut out = CutGeometry {
        tolerance_mm: tol,
        min_width_mm,
        ..CutGeometry::default()
    };
    for o in objects {
        let reused = reuse.and_then(|p| p.solo.get(&o.id).filter(|s| s.key.fits(o)).cloned());
        let solo = match reused {
            Some(solo) => solo,
            None if stop() => return None,
            None => Solo::cut(o, tol, min_width_mm),
        };
        out.per_object.insert(o.id, solo.pieces.clone());
        out.facts.insert(o.id, solo.facts);
        out.bounds.insert(o.id, solo.bounds);
        out.solo.insert(o.id, solo);
        out.order.push((o.id, Flags::of(o)));
        out.cross |= o.cut.mode.is_cross_object();
        out.bridged |= o.bridge.is_some();
    }
    if out.cross {
        if !cross::apply(objects, &mut out, tol, min_width_mm, stop) {
            return None;
        }
        dashes::take_wholes(objects, &mut out, tol);
    }
    if out.bridged && !bridges::apply(objects, &mut out, tol, min_width_mm, stop) {
        return None;
    }
    dashes::apply(objects, &mut out, tol, min_width_mm);
    for o in objects {
        let facts = out.facts(o.id);
        if facts.slivers > 0 {
            out.warnings
                .push(sliver_warning(&o.name, facts, min_width_mm));
        }
        if let Some(whole) = out.whole.get(&o.id) {
            out.warnings.push(whole_warning(&o.name, whole.lines));
        }
    }
    Some(Arc::new(out))
}

/// `primary` with what the objects of `extra` give on their own added for
/// the objects `primary` does not hold, as a seed for
/// [`objects_cut_geometry`]: a command that ran on a snapshot built the
/// pieces of its new object there, and the current document's build takes
/// them over. Only the first layer is ever taken, and only while its key
/// still fits, so a seed never gives a wrong piece.
pub(crate) fn merged_seed(
    primary: &Arc<CutGeometry>,
    extra: &Arc<CutGeometry>,
) -> Arc<CutGeometry> {
    if !same_f64(primary.tolerance_mm, extra.tolerance_mm)
        || !same_f64(primary.min_width_mm, extra.min_width_mm)
    {
        return primary.clone();
    }
    let mut out = (**primary).clone();
    for (id, solo) in &extra.solo {
        out.solo.entry(*id).or_insert_with(|| solo.clone());
    }
    Arc::new(out)
}

/// The warning about the `lines` of the object `name` that have too many
/// dashes and are cut whole.
pub fn whole_warning(name: &str, lines: usize) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    match lines {
        1 => format!("'{name}' has far too many dashes, so it is cut as a whole line."),
        n => format!("'{name}' has {n} lines with far too many dashes, so they are cut whole."),
    }
}

/// The warning about the filled slivers in the `facts` of the object `name`,
/// which are thinner than `width_mm` and not cut.
pub fn sliver_warning(name: &str, facts: PieceFacts, width_mm: f64) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("'{name}': {}", too_thin(facts, &format!("{width_mm} mm")))
}

/// What the person reads about the parts in `facts` thinner than `width`:
/// what is left out and why, and that a shape comes out in pieces.
pub(crate) fn too_thin(facts: PieceFacts, width: &str) -> String {
    let (parts, them, bridge) = if facts.slivers == 1 {
        ("1 part".to_string(), "it", "It is a narrow bridge")
    } else {
        let parts = format!("{} parts", facts.slivers);
        (parts, "them", "A narrow bridge is among them")
    };
    let mut text = format!(
        "FlatCraft leaves out {parts} thinner than {width}, because a blade cannot cut around {them}."
    );
    if facts.fell_apart > 0 {
        text.push_str(&format!(
            " {bridge}, so the shape may come out as several pieces."
        ));
    }
    text
}

/// The pieces of `o` cut with `options` (placed with `affine`), as
/// [`object_pieces_clipped`] gives them, with the lines that are not cut
/// solid split out first: in all lines and object outlines only the Cut
/// subpaths of each path go through the cut, and the others come back as
/// [`StyledLine`]s. A path whose every subpath is styled gives no piece.
/// The cross-object modes cut the whole object as it is.
#[allow(
    clippy::type_complexity,
    reason = "the five results of one cut, named where they are used"
)]
pub(crate) fn styled_pieces(
    o: &JobObject,
    options: &CutOptions,
    affine: Affine,
    tol: f64,
    min_width_mm: f64,
) -> (
    Vec<CutPiece>,
    PieceFacts,
    Option<Rect>,
    bool,
    Vec<StyledLine>,
) {
    let split = o
        .line_styles
        .as_deref()
        .filter(|_| !options.mode.is_cross_object())
        .and_then(|styles| split_styled(&o.geometry, styles, options, affine, tol));
    let Some((geometry, gone, styled)) = split else {
        let (pieces, facts, bounds, clipped) =
            object_pieces_clipped(&o.geometry, options, affine, tol, min_width_mm);
        return (pieces, facts, bounds, clipped, Vec::new());
    };
    let (mut pieces, facts, bounds, clipped) =
        object_pieces_clipped(&geometry, options, affine, tol, min_width_mm);
    pieces.retain(|p| !p.source.is_some_and(|i| gone.get(i) == Some(&true)));
    (pieces, facts, bounds, clipped, styled)
}

/// `geometry` with every subpath that is not cut solid taken out, by the
/// styles `styles`: the Cut part of each path (in its place, so sources
/// keep their index), which paths lost every subpath, and the lines taken
/// out, placed with `affine` and flattened within `tol`. `None` when every
/// subpath is cut solid.
#[allow(
    clippy::type_complexity,
    reason = "the three parts of one split, named where they are used"
)]
fn split_styled(
    geometry: &[CutPath],
    styles: &RingStyles,
    options: &CutOptions,
    affine: Affine,
    tol: f64,
) -> Option<(Vec<CutPath>, Vec<bool>, Vec<StyledLine>)> {
    let tolerance = if tol.is_finite() {
        tol.max(MIN_TOLERANCE_MM)
    } else {
        MIN_TOLERANCE_MM
    };
    let mut any = false;
    let mut out = Vec::with_capacity(geometry.len());
    let mut gone = vec![false; geometry.len()];
    let mut styled = Vec::new();
    for (i, p) in geometry.iter().enumerate() {
        let rings = styles.per_path.get(i);
        let style_of = |s: usize| {
            rings
                .and_then(|r| r.get(s))
                .map_or((None, &styles.object), |(ring, style)| (Some(*ring), style))
        };
        let parts = crate::shapes::index::subpaths(&p.path);
        if parts
            .iter()
            .enumerate()
            .all(|(s, _)| style_of(s).1.is_cut())
        {
            out.push(p.clone());
            continue;
        }
        any = true;
        let mut kept = BezPath::new();
        for (s, (part, closed)) in parts.into_iter().enumerate() {
            let (ring, style) = style_of(s);
            if style.is_cut() {
                kept.extend(part.elements().iter().copied());
                continue;
            }
            // A fill is cut along its edge, which a fill closes; else the
            // line is closed only if it is drawn closed.
            let filled = p.paint.fill.is_some() && options.mode.cuts_outlines();
            styled.push(StyledLine {
                source: Some(i),
                label: p.label.clone(),
                ring,
                style: style.clone(),
                path: flat_line(&(affine * part), closed || filled, tolerance),
            });
        }
        gone[i] = kept.elements().is_empty();
        out.push(CutPath {
            path: kept,
            ..p.clone()
        });
    }
    any.then_some((out, gone, styled))
}

/// `part` (one subpath) flattened within `tolerance` as a polyline, closed
/// when `closed` says so or when its ends meet.
fn flat_line(part: &BezPath, closed: bool, tolerance: f64) -> BezPath {
    let mut points: Vec<Point> = Vec::new();
    flatcraft_path::flatten::lines(part.iter(), tolerance, |el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => points.push(p),
        // `flatten` only emits moves, lines and closes.
        _ => {}
    });
    let mut out = BezPath::new();
    let Some((first, rest)) = points.split_first() else {
        return out;
    };
    let closed = closed
        || rest
            .last()
            .is_some_and(|l| l.distance(*first) < CLOSE_TOLERANCE_MM);
    out.move_to(*first);
    for q in rest {
        out.line_to(*q);
    }
    if closed {
        out.close_path();
    }
    out
}

/// The pieces of one object's source paths placed with `affine`, what the
/// cut left out, and the box of what is cut ([`path_box`] of each path).
/// The cross-object modes are cut as if the object were alone: a merged
/// outline welds the object's own paths, a visible outline leaves out what
/// its later paths cover. Their box is the box of the object outlines,
/// which holds every piece.
pub fn object_pieces(
    geometry: &[CutPath],
    options: &CutOptions,
    affine: Affine,
    tol: f64,
    min_width_mm: f64,
) -> (Vec<CutPiece>, PieceFacts, Option<Rect>) {
    let (pieces, facts, bounds, _) =
        object_pieces_clipped(geometry, options, affine, tol, min_width_mm);
    (pieces, facts, bounds)
}

/// [`object_pieces`], and whether a visible outline left out what its own
/// later paths cover.
fn object_pieces_clipped(
    geometry: &[CutPath],
    options: &CutOptions,
    affine: Affine,
    tol: f64,
    min_width_mm: f64,
) -> (Vec<CutPiece>, PieceFacts, Option<Rect>, bool) {
    let options = &for_knife(options, min_width_mm);
    match options.mode {
        CutMode::AllLines | CutMode::ObjectOutlines => {
            let (pieces, facts, bounds) =
                outline_pieces(geometry, options, affine, tol, min_width_mm);
            (pieces, facts, bounds, false)
        }
        CutMode::MergedOutline => {
            let painted: Vec<cross::Painted> = geometry
                .iter()
                .map(|p| cross::painted(p, options, affine, tol, min_width_mm))
                .collect();
            let (pieces, facts) = cross::weld(&[(geometry, &painted[..])], tol, min_width_mm);
            let bounds = cut_bounds_of(
                geometry,
                options,
                affine,
                Knife {
                    tolerance_mm: tol,
                    min_width_mm,
                },
                false,
            );
            (pieces, facts, bounds, false)
        }
        CutMode::VisibleOutline => {
            let outlines = CutOptions {
                mode: CutMode::ObjectOutlines,
                ..*options
            };
            let (pieces, facts, bounds) =
                outline_pieces(geometry, &outlines, affine, tol, min_width_mm);
            let painted: Vec<cross::Painted> = geometry
                .iter()
                .map(|p| cross::painted(p, options, affine, tol, min_width_mm))
                .collect();
            let (pieces, clipped) = cross::visible_alone(&pieces, &painted, tol);
            (pieces, facts, bounds, clipped)
        }
    }
}

/// [`object_pieces`] for the modes that cut every path on its own.
fn outline_pieces(
    geometry: &[CutPath],
    options: &CutOptions,
    affine: Affine,
    tol: f64,
    min_width_mm: f64,
) -> (Vec<CutPiece>, PieceFacts, Option<Rect>) {
    let mut pieces = Vec::new();
    let mut facts = PieceFacts::default();
    let mut bounds: Option<Rect> = None;
    for (i, p) in geometry.iter().enumerate() {
        let (cut, left) = cut_path_counted(p, options, affine, tol, min_width_mm);
        let slivers = left.slivers;
        facts.slivers += slivers;
        facts.fell_apart += left.fell_apart;
        if let Some(b) = path_box(p, options, affine, &cut, slivers) {
            bounds = Some(bounds.map_or(b, |a| a.union(b)));
        }
        // A stroke-less fill that gives nothing, not even a sliver: no
        // area, or thinner than the tolerance. It is not visible.
        if cut.is_empty()
            && slivers == 0
            && p.paint.stroke.is_none()
            && !p.path.elements().is_empty()
        {
            facts.no_area += 1;
        }
        pieces.extend(cut.into_iter().map(|path| CutPiece {
            source: Some(i),
            label: p.label.clone(),
            path,
            dash: false,
        }));
    }
    (pieces, facts, bounds)
}

/// The cut paths of `object` placed with `placed_affine`, in mat mm.
pub fn cut_paths(
    object: &Object,
    placed_affine: Affine,
    tolerance_mm: f64,
    min_width_mm: f64,
) -> Vec<BezPath> {
    object
        .geometry
        .iter()
        .flat_map(|p| cut_path(p, &object.cut, placed_affine, tolerance_mm, min_width_mm))
        .collect()
}

/// What a box of what is cut is measured with: the plotter's flatten
/// tolerance and the knife's narrowest feature (`report::min_width_mm`),
/// the same two the cut geometry is built with, so a command's box and
/// the cached one ([`CutGeometry::bounds`]) are equal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knife {
    pub tolerance_mm: f64,
    pub min_width_mm: f64,
}

impl Default for Knife {
    /// The default plotter: 0.01 mm tolerance, a 0.25 mm blade offset.
    fn default() -> Self {
        Self {
            tolerance_mm: BOUNDS_TOLERANCE_MM,
            min_width_mm: 0.125,
        }
    }
}

/// Bounding box of what is cut of the object in mat mm, cut with `knife`;
/// `None` if the object has no paths. The same rule as the boxes of the
/// cut geometry ([`CutGeometry::bounds`]): a fill is cut, so a sliver that
/// is not cut never counts (see [`path_box`]). Each box is kept per
/// shape, scale, turn and cut options (not position), so asking again is
/// cheap. A fill-only path with no area (cut as nothing) still counts with
/// its centre line.
pub fn cut_bounds(object: &Object, knife: Knife) -> Option<Rect> {
    #[cfg(test)]
    tests::CUT_BOUNDS_CALLS.with(|n| n.set(n.get() + 1));
    cut_bounds_in(BOUNDS_MEMO.get_or_init(Default::default), object, knife)
}

/// [`cut_bounds`] with its boxes kept in `memo`.
fn cut_bounds_in(
    memo: &std::sync::Mutex<BoundsMemo>,
    object: &Object,
    knife: Knife,
) -> Option<Rect> {
    if let Some(b) = &object.bridge {
        return crate::bridge::span::band_box(
            &crate::bridge::object::placed_points(object),
            b.width_mm,
        );
    }
    let mut centred = object.transform;
    centred.center_mm = Point::ORIGIN;
    let key = BoundsMemoKey::of(object, knife);
    let found = memo
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&key, &object.geometry);
    let at_origin = match found {
        Some(b) => b,
        None => {
            #[cfg(feature = "build-counters")]
            BOXES_MEASURED.with(|n| n.set(n.get() + 1));
            let affine = centred.affine(object.local_bounds);
            let styled = crate::line_styles::has_any(object);
            let b = cut_bounds_of(&object.geometry, &object.cut, affine, knife, styled);
            memo.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .put(key, &object.geometry, b);
            b
        }
    };
    at_origin.map(|b| b + object.transform.center_mm.to_vec2())
}

/// A box that holds everything the object can cut, without cutting it:
/// its drawn paths placed, grown by the furthest a stroke reaches past
/// them (half its miter limit, at least one width, so caps and round
/// joins fit too). Never smaller than [`cut_bounds`]; cheap, for finding
/// the objects near another.
pub fn loose_bounds(o: &JobObject) -> Option<Rect> {
    if let Some(b) = &o.bridge {
        return crate::bridge::span::band_box(&crate::bridge::placed_points_of(o), b.key.width_mm);
    }
    loose_box(&o.geometry, &o.transform, o.local_bounds)
}

/// [`loose_bounds`] of a document object: never smaller than
/// [`cut_bounds`], and cheap (no cut geometry is built).
pub fn loose_object_bounds(o: &Object) -> Option<Rect> {
    if let Some(b) = &o.bridge {
        return crate::bridge::span::band_box(&crate::bridge::object::placed_points(o), b.width_mm);
    }
    loose_box(&o.geometry, &o.transform, o.local_bounds)
}

/// The box of [`loose_bounds`] for `geometry` placed by `transform`.
fn loose_box(geometry: &[CutPath], transform: &Transform, local_bounds: Rect) -> Option<Rect> {
    let affine = transform.affine(local_bounds);
    let mut drawn: Option<Rect> = None;
    let mut widest = 0.0_f64;
    for p in geometry.iter() {
        // `M x y Z` has no segment and may still show as a dot: its points
        // are the box, not the 0,0 kurbo gives a path without segments.
        let b = match flatcraft_core::geometry::has_segments(&p.path) {
            true => p.path.bounding_box(),
            false => p.path.control_box(),
        };
        drawn = Some(drawn.map_or(b, |d| d.union(b)));
        if let Some(s) = p.paint.stroke {
            // How far past the path a corner of the stroke reaches, in
            // stroke widths: half, or half the miter limit.
            let reach = match s.join {
                flatcraft_core::geometry::Join::Miter { limit } => (limit / 2.0).max(1.0),
                _ => 1.0,
            };
            widest = widest.max(s.width_mm * reach);
        }
    }
    let d = drawn?;
    let placed = [
        Point::new(d.x0, d.y0),
        Point::new(d.x1, d.y0),
        Point::new(d.x0, d.y1),
        Point::new(d.x1, d.y1),
    ]
    .map(|p| affine * p);
    let mut b = Rect::from_points(placed[0], placed[1]);
    for p in &placed[2..] {
        b = b.union_pt(*p);
    }
    let scale = transform.scale_x.abs().max(transform.scale_y.abs());
    let grow = widest * scale + 0.01;
    Some(b.inflate(grow, grow))
}

/// What a box of [`cut_bounds`] and the outline ([`cut_outline`]) depend on, but the position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct BoundsMemoKey {
    geometry: usize,
    numbers: [u64; 10],
    mirror: bool,
    mode: u8,
    strokes: u8,
    /// It has a line style other than cut.
    styled: bool,
}

impl BoundsMemoKey {
    pub(crate) fn of(object: &Object, knife: Knife) -> Self {
        let t = &object.transform;
        Self {
            geometry: Arc::as_ptr(&object.geometry) as usize,
            numbers: [
                t.scale_x,
                t.scale_y,
                t.rotation_deg,
                object.local_bounds.x0,
                object.local_bounds.y0,
                object.local_bounds.x1,
                object.local_bounds.y1,
                auto_threshold_mm(&object.cut, knife.min_width_mm),
                knife.min_width_mm,
                knife.tolerance_mm,
            ]
            .map(f64::to_bits),
            mirror: t.mirror,
            mode: object.cut.mode as u8,
            strokes: object.cut.strokes as u8,
            styled: crate::line_styles::has_any(object),
        }
    }
}

/// The boxes [`cut_bounds`] worked out, the most recently used ones. Each
/// holds its geometry weakly: it never keeps a closed document's shapes
/// alive, and a box whose geometry is gone (or whose address now belongs
/// to other geometry) is never used. At most [`BOUNDS_MEMO_SIZE`] boxes.
#[derive(Debug)]
struct BoundsMemo(Recent<BoundsMemoKey, (std::sync::Weak<Vec<CutPath>>, Option<Rect>)>);

impl Default for BoundsMemo {
    fn default() -> Self {
        Self(Recent::new(BOUNDS_MEMO_SIZE, usize::MAX))
    }
}

impl BoundsMemo {
    fn get(&mut self, key: &BoundsMemoKey, geometry: &Arc<Vec<CutPath>>) -> Option<Option<Rect>> {
        let (of, bounds) = self.0.get(key)?;
        let same = std::ptr::eq(of.as_ptr(), Arc::as_ptr(geometry));
        same.then_some(*bounds)
    }

    fn put(&mut self, key: BoundsMemoKey, geometry: &Arc<Vec<CutPath>>, bounds: Option<Rect>) {
        let alive = |(of, _): &(std::sync::Weak<_>, _)| of.strong_count() > 0;
        let entry = (Arc::downgrade(geometry), bounds);
        self.0.put(key, entry, 0, alive);
    }
}

#[cfg(feature = "build-counters")]
thread_local! {
    static BOXES_MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many boxes [`cut_bounds`] really measured on this thread. Test
/// instrumentation: only with the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn boxes_measured_here() -> usize {
    BOXES_MEASURED.with(std::cell::Cell::get)
}

/// The memo of [`cut_bounds`], for every session of the process.
static BOUNDS_MEMO: std::sync::OnceLock<std::sync::Mutex<BoundsMemo>> = std::sync::OnceLock::new();

/// At most this many boxes are kept; the least recently used go first. More
/// than a large design has objects: every command measures them all, and with
/// too few kept it would do so anew each time.
const BOUNDS_MEMO_SIZE: usize = 8192;

/// `options` for a box of what is cut with `knife`. The cross-object modes take
/// the object outlines: they hold every piece that is cut, whatever the other
/// objects do.
fn for_box(options: &CutOptions, knife: Knife) -> CutOptions {
    let mut options = for_knife(options, knife.min_width_mm);
    if options.mode.is_cross_object() {
        options.mode = CutMode::ObjectOutlines;
    }
    options
}

/// [`cut_bounds`] of geometry placed with `affine` and cut with `options`,
/// worked out every time. `styled` says that a line of the object has a style
/// other than cut.
pub fn cut_bounds_of(
    geometry: &[CutPath],
    options: &CutOptions,
    affine: Affine,
    knife: Knife,
    styled: bool,
) -> Option<Rect> {
    let whole = draws_whole(options, styled);
    let options = &for_box(options, knife);
    geometry
        .iter()
        .filter_map(|p| measured(p, options, affine, knife, whole)?.bounds())
        .reduce(|a, b| a.union(b))
}

/// The lines that [`cut_bounds`] measures, as they lie on the mat, flattened
/// ([`Traced::new`]): `None` when it is.
pub fn cut_outline(object: &Object, knife: Knife) -> Option<Traced> {
    if let Some(b) = &object.bridge {
        let points = crate::bridge::object::placed_points(object);
        return band_outline(&points, b.width_mm);
    }
    let whole = draws_whole(&object.cut, crate::line_styles::has_any(object));
    let options = for_box(&object.cut, knife);
    let affine = object.transform.affine(object.local_bounds);
    let measured = |p| measured(p, &options, affine, knife, whole);
    let all = object.geometry.iter().filter_map(measured);
    let all: Vec<Drawn> = all.collect();
    (!all.is_empty()).then(|| Traced::new(&all))
}

/// The band of a bridge along `points` with round ends: it holds the band as
/// it is cut and fills its [`crate::bridge::span::band_box`].
fn band_outline(points: &[[f64; 2]], width_mm: f64) -> Option<Traced> {
    let mut line = BezPath::new();
    line.move_to(Point::from((points.first()?[0], points.first()?[1])));
    for p in &points[1..] {
        line.line_to(Point::from((p[0], p[1])));
    }
    let style = Stroke::new(width_mm).with_caps(kurbo::Cap::Round);
    let band = kurbo::stroke(
        line.iter(),
        &style,
        &StrokeOpts::default(),
        BOUNDS_TOLERANCE_MM,
    );
    Some(Traced::new(&[Drawn {
        band: Some(band),
        ..Drawn::default()
    }]))
}

/// What one path takes on the mat: its box and its outline are both made of
/// this.
#[derive(Debug, Default)]
struct Drawn {
    /// The edges of its stroke.
    band: Option<BezPath>,
    /// Its line, and whether that is the edge of a filled area.
    line: Option<(BezPath, bool)>,
    /// The pieces that are left of it where slivers are not cut.
    pieces: Vec<BezPath>,
}

impl Drawn {
    fn bounds(&self) -> Option<Rect> {
        let line = self.line.iter().map(|(line, _)| line);
        let all = self.band.iter().chain(line).chain(&self.pieces);
        all.map(Shape::bounding_box).reduce(|a, b| a.union(b))
    }
}

/// Whether the job draws the edges of an object as they are, slivers too: a
/// line with a style does not go through the cut ([`styled_pieces`]). The
/// modes across objects cut every line solid.
fn draws_whole(options: &CutOptions, styled: bool) -> bool {
    styled && !options.mode.is_cross_object()
}

/// What a box of `path` measures (see [`path_box`]). `options` are those of
/// [`for_box`]; `whole` is [`draws_whole`].
fn measured(
    path: &CutPath,
    options: &CutOptions,
    affine: Affine,
    knife: Knife,
    whole: bool,
) -> Option<Drawn> {
    if !whole && cuts_its_fill(path, options, affine) {
        let (pieces, left) = cut_path_counted(
            path,
            options,
            affine,
            knife.tolerance_mm,
            knife.min_width_mm,
        );
        if left.slivers > 0 {
            return (!pieces.is_empty()).then(|| Drawn {
                pieces,
                ..Drawn::default()
            });
        }
    }
    drawn_shape(path, options, affine)
}

/// The lines of a piece for [`crate::shape_pack`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Traced {
    pub outline: Outline,
    /// How far they may be off the real ones, mm: nothing for straight lines.
    pub tolerance_mm: f64,
}

/// What curves are flattened with, mm, and how far they may be off then:
/// kurbo aims at the first and does not promise it.
const FLAT_MM: f64 = 0.005;
const CURVE_OFF_MM: f64 = 0.01;

/// How near to its start a line that was cut is closed, mm: twice what the
/// files thin it by.
const BACK_MM: f64 = 0.1;

impl Traced {
    fn new(all: &[Drawn]) -> Self {
        let mut own = Self::default();
        for drawn in all {
            if let Some(band) = &drawn.band {
                own.add(band, true);
                own.tolerance_mm = CURVE_OFF_MM + BOUNDS_TOLERANCE_MM;
            }
            if let Some((line, filled)) = &drawn.line {
                own.add(line, *filled);
            }
            for piece in &drawn.pieces {
                own.add(piece, true);
            }
        }
        own
    }

    /// The lines `paths` as they are drawn.
    pub fn of_lines(paths: &[CutPath]) -> Self {
        let mut own = Self::default();
        for p in paths {
            own.add(&p.path, false);
        }
        own
    }

    /// The edge of `b`.
    pub fn of_box(b: Rect) -> Self {
        let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)];
        let edge = corners.map(Point::from).to_vec();
        Self {
            outline: Outline {
                loops: vec![(edge, true)],
            },
            tolerance_mm: 0.0,
        }
    }

    /// Adds the subpaths of `path`; `filled`: an open one is an area too.
    fn add(&mut self, path: &BezPath, filled: bool) {
        let curve = |el: &PathEl| matches!(el, PathEl::QuadTo(..) | PathEl::CurveTo(..));
        if path.elements().iter().any(curve) {
            self.tolerance_mm = self.tolerance_mm.max(CURVE_OFF_MM);
        }
        let mut flat = Vec::new();
        flatcraft_path::flatten::lines(path.iter(), FLAT_MM, |el| flat.push(el));
        for sub in subpaths(flat) {
            let ends = sub.segments.iter().filter_map(PathEl::end_point);
            let mut points: Vec<Point> = std::iter::once(sub.start).chain(ends).collect();
            let closed =
                sub.closed || filled || (points.len() > 3 && points[0] == points[points.len() - 1]);
            if closed && points.len() > 1 && points[0] == points[points.len() - 1] {
                points.pop();
            }
            self.outline.loops.push((points, closed));
        }
    }

    /// Adds the line through `points` as the tip went, which is off the real
    /// one by `off_mm` at most. Where it came back to its start it is closed;
    /// what it cut on from there is a line of its own.
    pub(crate) fn add_cut(&mut self, points: &[Point], off_mm: f64) {
        self.tolerance_mm = self.tolerance_mm.max(off_mm);
        let Some(first) = points.first() else {
            return;
        };
        let back = (3..points.len()).find(|i| points[*i].distance(*first) <= BACK_MM);
        let loops = &mut self.outline.loops;
        match back {
            Some(i) => {
                loops.push((points[..i].to_vec(), true));
                if i + 1 < points.len() {
                    loops.push((points[i..].to_vec(), false));
                }
            }
            None => loops.push((points.to_vec(), false)),
        }
    }

    /// With the lines of `other` too.
    pub fn join(&mut self, other: Self) {
        self.outline.loops.extend(other.outline.loops);
        self.tolerance_mm = self.tolerance_mm.max(other.tolerance_mm);
    }

    /// With every point where `to` puts it.
    #[must_use]
    pub fn moved(&self, to: impl Fn(Point) -> Point) -> Self {
        let loops = self.outline.loops.iter();
        let loops = loops.map(|(l, closed)| (l.iter().map(|p| to(*p)).collect(), *closed));
        Self {
            outline: Outline {
                loops: loops.collect(),
            },
            tolerance_mm: self.tolerance_mm,
        }
    }

    /// With fewer lines ([`Outline::simple`]).
    #[must_use]
    pub fn simple(self) -> Self {
        let (outline, off) = self.outline.simple();
        Self {
            outline,
            tolerance_mm: self.tolerance_mm + off,
        }
    }
}

/// True if the cut of `path` is the edge of its fill (an outline mode,
/// a fill, no outline stroke): only such a cut can drop slivers.
fn cuts_its_fill(path: &CutPath, options: &CutOptions, affine: Affine) -> bool {
    options.mode.cuts_outlines()
        && path.paint.fill.is_some()
        && outline_style(path.paint, options, affine).is_none()
}

/// The box of what is cut of `path`, given its cut `cut` and how many
/// slivers it dropped: the pieces themselves when slivers were dropped (so
/// they never count), else the box of the drawn shape ([`shape_bounds`]),
/// which follows curves exactly and holds every piece.
pub(crate) fn path_box(
    path: &CutPath,
    options: &CutOptions,
    affine: Affine,
    cut: &[BezPath],
    slivers: usize,
) -> Option<Rect> {
    if slivers > 0 {
        return cut
            .iter()
            .map(Shape::bounding_box)
            .reduce(|a, b| a.union(b));
    }
    shape_bounds(path, options, affine)
}

/// The placed width of the stroke of `paint` when the stroke mode Auto
/// cuts it once, along its middle, because it is thinner than the
/// object's threshold (for a knife whose narrowest feature is
/// `min_width_mm`, see [`auto_threshold_mm`]), else `None`.
pub fn auto_centre_line_width(
    paint: Paint,
    options: &CutOptions,
    affine: Affine,
    min_width_mm: f64,
) -> Option<f64> {
    let s = paint.stroke?;
    let width = placed_width(s.width_mm, affine);
    (options.mode.cuts_outlines()
        && options.strokes == StrokeMode::Auto
        && width.is_finite()
        && width < auto_threshold_mm(options, min_width_mm))
    .then_some(width)
}

/// The placed width of the stroke of `paint` when it is cut around its
/// outline (both edges) by a knife whose narrowest feature is
/// `min_width_mm`, else `None`.
pub fn outline_width(
    paint: Paint,
    options: &CutOptions,
    affine: Affine,
    min_width_mm: f64,
) -> Option<f64> {
    if !options.mode.cuts_outlines() {
        return None;
    }
    outline_style(paint, &for_knife(options, min_width_mm), affine).map(|s| s.width)
}

/// The box of the drawn shape of `path` as it is cut: the stroke outline
/// for an outlined stroke, else the centre line (a fill's edge lies on it).
fn shape_bounds(path: &CutPath, options: &CutOptions, affine: Affine) -> Option<Rect> {
    drawn_shape(path, options, affine)?.bounds()
}

/// What [`shape_bounds`] measures.
fn drawn_shape(path: &CutPath, options: &CutOptions, affine: Affine) -> Option<Drawn> {
    let placed = affine * &path.path;
    let outlines = options.mode.cuts_outlines();
    let filled = outlines && path.paint.fill.is_some();
    let style = outlines
        .then(|| outline_style(path.paint, options, affine))
        .flatten();
    let Some(style) = style.filter(|_| is_finite(&placed)) else {
        return flatcraft_core::geometry::has_segments(&placed).then(|| Drawn {
            line: Some((placed, filled)),
            ..Drawn::default()
        });
    };
    let closed = close_meeting_ends(&placed);
    let band = kurbo::stroke(
        closed.iter(),
        &style,
        &StrokeOpts::default(),
        BOUNDS_TOLERANCE_MM,
    );
    // A line without length has edges only when its ends are round or square.
    // With flat ends nothing of it shows, and the empty band would have its
    // box at 0,0.
    let filled = filled && flatcraft_core::geometry::has_segments(&placed);
    flatcraft_core::geometry::has_segments(&band).then(|| Drawn {
        band: Some(band),
        line: filled.then_some((placed, true)),
        pieces: Vec::new(),
    })
}

/// The cut paths of one source path, in mat mm. One source path may give
/// several cut paths (the edges of its painted area).
pub fn cut_path(
    path: &CutPath,
    options: &CutOptions,
    placed_affine: Affine,
    tolerance_mm: f64,
    min_width_mm: f64,
) -> Vec<BezPath> {
    cut_path_counted(path, options, placed_affine, tolerance_mm, min_width_mm).0
}

/// [`cut_path`], and what it dropped (`slivers` and `fell_apart`). The cross-object
/// modes cut one path as object outlines do: what other paths change is
/// worked out by [`object_pieces`] and [`objects_cut_geometry`].
pub fn cut_path_counted(
    path: &CutPath,
    options: &CutOptions,
    placed_affine: Affine,
    tolerance_mm: f64,
    min_width_mm: f64,
) -> (Vec<BezPath>, PieceFacts) {
    let placed = placed_affine * &path.path;
    let options = &for_knife(options, min_width_mm);
    match options.mode {
        CutMode::AllLines => (vec![placed], PieceFacts::default()),
        CutMode::ObjectOutlines | CutMode::MergedOutline | CutMode::VisibleOutline => {
            let tolerance = if tolerance_mm.is_finite() {
                tolerance_mm.max(MIN_TOLERANCE_MM)
            } else {
                MIN_TOLERANCE_MM
            };
            let min_width = if min_width_mm.is_finite() {
                min_width_mm.max(0.0)
            } else {
                0.0
            };
            object_outlines(
                placed,
                path.paint,
                options,
                placed_affine,
                tolerance,
                min_width,
            )
        }
    }
}

/// Placed stroke width: the source width times `sqrt(|det|)` of the
/// placement.
fn placed_width(width_mm: f64, affine: Affine) -> f64 {
    width_mm * affine.determinant().abs().sqrt()
}

/// The kurbo stroke style if this stroke is cut as an outline.
fn outline_style(paint: Paint, options: &CutOptions, affine: Affine) -> Option<Stroke> {
    let s = paint.stroke?;
    let width = placed_width(s.width_mm, affine);
    let outline = match options.strokes {
        StrokeMode::CentreLine => false,
        StrokeMode::Outline => true,
        // Resolved for the knife by every entry point; the default blade
        // otherwise.
        StrokeMode::Auto => width >= auto_threshold_mm(options, 0.0),
    };
    if !outline || !width.is_finite() || width <= 0.0 {
        return None;
    }
    let style = Stroke::new(width).with_caps(match s.cap {
        Cap::Butt => kurbo::Cap::Butt,
        Cap::Round => kurbo::Cap::Round,
        Cap::Square => kurbo::Cap::Square,
    });
    Some(match s.join {
        Join::Miter { limit } => style.with_join(kurbo::Join::Miter).with_miter_limit(limit),
        Join::Round => style.with_join(kurbo::Join::Round),
        Join::Bevel => style.with_join(kurbo::Join::Bevel),
    })
}

fn object_outlines(
    placed: BezPath,
    paint: Paint,
    options: &CutOptions,
    affine: Affine,
    tolerance: f64,
    min_width: f64,
) -> (Vec<BezPath>, PieceFacts) {
    if !is_finite(&placed) {
        // Booleans need finite coordinates; the pipeline refuses the rest.
        return (vec![placed], PieceFacts::default());
    }
    let style = outline_style(paint, options, affine);
    let shapes = match (paint.fill, style) {
        // Stroke-only paths with a centre-line stroke and unpainted paths:
        // the path itself.
        (None, None) => return (vec![placed], PieceFacts::default()),
        // A fill with no stroke or a centre-line stroke.
        (Some(rule), None) => {
            let stroke_width = paint
                .stroke
                .map(|s| placed_width(s.width_mm, affine))
                .filter(|w| w.is_finite());
            return fill_edges(&placed, fill_rule(rule), stroke_width, tolerance, min_width);
        }
        (fill, Some(style)) => outlined_area(&placed, fill, &style, tolerance),
    };
    let rings = shapes
        .iter()
        .flatten()
        .filter(|c| c.len() >= 3)
        .map(|c| ring(c))
        .collect();
    (rings, PieceFacts::default())
}

/// The painted area of the placed path `placed` with an outline stroke
/// `style`: the stroke's outline, united with the fill (under its own
/// rule) if it has one. Shapes of oriented contours (outer edges one way,
/// holes the other), so a later boolean may read them with the non-zero
/// rule.
pub(crate) fn outlined_area(
    placed: &BezPath,
    fill: Option<FillRule>,
    style: &Stroke,
    tolerance: f64,
) -> Vec<Vec<Contour>> {
    let closed = close_meeting_ends(placed);
    let outline = kurbo::stroke(
        closed.iter(),
        style,
        &StrokeOpts::default(),
        tolerance / 4.0,
    );
    let outline = contours(outline.iter(), tolerance / 4.0);
    let outline = boolean(&outline, &[], OverlayFill::NonZero, tolerance);
    let outline: Vec<Contour> = outline.into_iter().flatten().collect();
    let bands = bands(&closed, style.width / 2.0, tolerance / 2.0);
    let stroke = boolean(&outline, &bands, OverlayFill::NonZero, tolerance);
    let stroke: Vec<Contour> = stroke.into_iter().flatten().collect();
    match fill {
        // Fill first, as its own rule, then united with the stroke.
        Some(rule) => {
            let fill = contours(placed.iter(), tolerance / 2.0);
            let fill = boolean(&fill, &[], fill_rule(rule), tolerance);
            let fill: Vec<Contour> = fill.into_iter().flatten().collect();
            boolean(&fill, &stroke, OverlayFill::NonZero, tolerance)
        }
        None => stroke.into_iter().map(|c| vec![c]).collect(),
    }
}

/// The cut paths of a fill with no stroke (`stroke_width` is `None`) or
/// with a centre-line stroke of that placed width: the edge of the
/// fill under its own rule. The thin stroke lies on that edge,
/// except along the implicit closing edge of an open subpath, which
/// must be cut to free the fill.
///
/// A subpath whose own fill is hidden under its stroke is a line (a
/// straight line, a hand-drawn line with jitter, a line with a
/// slight kink, often drawn with the default fill). It shows only
/// through its stroke, so its centre line is cut and it stays out
/// of the fill: its slivers would be cut as tiny loops or as a
/// second cut next to the first. "Hidden" compares the mean width
/// of the fill (`mean_width`) with the stroke width, at least the
/// tolerance. An open subpath has no stroke along its implicit
/// closing chord, so there the bound is half the stroke width; it is
/// cut as drawn. A stroked subpath narrower than `min_width` (half the
/// blade offset) is a line as well, whatever its stroke. A closed line
/// is a thin slot: with a mean width of [`hairline_mm`] or more it is cut
/// as drawn, a ring with both sides. Below that it is a hairline that
/// runs back along itself, and it is cut once, along its `spine`.
/// Without a stroke a fill thinner than the tolerance is not visible and
/// no knife can cut it, so it is dropped; one thinner than `min_width`
/// is a sliver the blade cannot follow, so it is dropped and counted
/// (the second value). A sliver the boolean makes of a stroked path (a
/// thin even-odd frame) is cut once, along its middle ([`sliver_once`]),
/// never along both edges.
///
/// A shape wide on average but thin along part of its length (the bar of
/// a dumbbell) has necks ([`split_necks`]): a stroked neck is cut once
/// along its spine, a fill-only one is dropped and counted, and the wide
/// parts are cut as rings.
///
/// The stroked centre line of a subpath that makes the fill is cut too
/// where it leaves the fill's edge ([`spurs`]): a closed shape with a tail
/// drawn in the same subpath keeps its tail.
///
/// Known gaps: a stroked subpath without area that lies inside a filled
/// area of the same path is cut into the piece. The ends of a closed
/// hairline are looked
/// for over a reach of 0.2 mm, which can pick the apex of a narrow "V"
/// instead of an end; such a ring is then cut as drawn, with both sides.
/// A branched hairline (a closed "Y", "T", "X" or star) has more than two
/// ends: it is cut once along its skeleton ([`band_cut`]).
fn fill_edges(
    placed: &BezPath,
    rule: OverlayFill,
    stroke_width: Option<f64>,
    tolerance: f64,
    min_width: f64,
) -> (Vec<BezPath>, PieceFacts) {
    let mut fill: Vec<Contour> = Vec::new();
    let mut lines: Vec<BezPath> = Vec::new();
    // The stroked centre lines of the subpaths that make the fill, for
    // their spurs.
    let mut centre: Vec<Contour> = Vec::new();
    // The fill of the last subpath that is not a line: the result if it
    // is the only one.
    let mut last = Vec::new();
    for sub in subpaths(placed.iter()) {
        let contour = sub.contour(tolerance / 2.0);
        let own = match &contour {
            Some(c) => boolean(std::slice::from_ref(c), &[], rule, tolerance),
            None => Vec::new(),
        };
        // A stroked fill below the knife's narrowest feature is a line
        // too: cut once, never dropped, since its stroke shows.
        let hidden_below = match stroke_width {
            Some(w) if sub.ends_meet() => w.max(min_width),
            Some(w) => (w / 2.0).max(min_width),
            None => 0.0,
        };
        let width = mean_width(&own);
        if width < hidden_below.max(tolerance) {
            if stroke_width.is_some() && !sub.segments.is_empty() {
                let hairline = sub.ends_meet() && width < hairline_mm(tolerance, min_width);
                let reach = spine_reach(hairline_mm(tolerance, min_width));
                let area: Vec<Contour> = own.iter().flatten().cloned().collect();
                lines.push(
                    match hairline
                        .then(|| band_cut(&sub.points(tolerance / 2.0), &area, reach, min_width))
                    {
                        Some(Some(cut)) => cut,
                        _ => sub.elements().collect(),
                    },
                );
            }
        } else if let Some(c) = contour {
            if stroke_width.is_some() {
                let mut line = sub.points(tolerance / 2.0);
                if sub.closed
                    && let Some(first) = line.first().copied()
                {
                    line.push(first);
                }
                centre.push(line);
            }
            fill.push(c);
            last = own;
        }
    }
    let edges = if fill.len() == 1 {
        last
    } else {
        boolean(&fill, &[], rule, tolerance)
    };
    // The spurs first, against every shape of the fill: a centre line on
    // the edge of a band that is dropped or cut once below is that band's
    // edge, never a spur.
    let spur_cuts = spurs(&centre, &edges, tolerance);
    // Thinner than the tolerance: not visible, dropped without a word.
    // Thinner than the knife's narrowest feature: a sliver, whose two
    // edges both lie inside the blade's swing, so they are never both
    // cut. A stroked sliver shows through its stroke: it is cut once,
    // along its middle ([`sliver_once`]). A fill-only one is dropped and
    // counted.
    let mut left = PieceFacts::default();
    let mut once: Vec<BezPath> = Vec::new();
    let mut kept: Vec<Vec<Contour>> = Vec::new();
    // A shape wide on average can still be thin along part of its length
    // (a dumbbell's bar): its necks are cut like slivers ([`split_necks`])
    // and its wide parts are checked again, as shapes of their own.
    let mut queue: std::collections::VecDeque<(Vec<Contour>, bool)> =
        edges.into_iter().map(|s| (s, true)).collect();
    while let Some((shape, whole)) = queue.pop_front() {
        let w = mean_width(std::slice::from_ref(&shape));
        if w < tolerance {
            continue;
        }
        if w < min_width {
            match stroke_width {
                Some(_) => once.extend(sliver_once(&shape, &centre, min_width)),
                None => left.slivers += 1,
            }
            continue;
        }
        if whole && let Some(split) = split_necks(&shape, min_width, tolerance) {
            let cut = match stroke_width {
                // Each neck once, along its spine or skeleton; if one
                // has neither, the shape is cut as drawn.
                Some(_) => split
                    .necks
                    .iter()
                    .map(|n| neck_cut(n, min_width))
                    .collect::<Option<Vec<_>>>(),
                None => {
                    left.slivers += split.necks.len();
                    left.fell_apart += usize::from(split.falls_apart(min_width));
                    Some(Vec::new())
                }
            };
            if let Some(cut) = cut {
                once.extend(cut);
                for (k, part) in split.wide.into_iter().enumerate() {
                    queue.insert(k, (part, false));
                }
                continue;
            }
        }
        kept.push(shape);
    }
    let mut out: Vec<BezPath> = kept
        .iter()
        .flatten()
        .filter(|c| c.len() >= 3)
        .map(|c| ring(c))
        .collect();
    out.extend(lines);
    out.extend(once);
    out.extend(spur_cuts);
    (out, left)
}

/// The one cut of a stroked sliver `shape` (an outer contour and its
/// holes, from the fill boolean): never both of its edges.
///
/// - A band between two rings (one hole, like a thin frame): the middle
///   ring, each point halfway between a point of the outer ring and the
///   nearest point of the hole ([`mid_ring`]).
/// - A strip with no hole (a crescent): its spine, or its skeleton when
///   it branches ([`band_cut`]).
/// - When neither can be built and checked: the longest of the stroked
///   centre lines `centre` that runs along the shape, else the shape's
///   outer contour. One line either way.
pub(crate) fn sliver_once(
    shape: &[Contour],
    centre: &[Contour],
    min_width: f64,
) -> Option<BezPath> {
    let reach = 4.0 * min_width.max(HAIRLINE_MM);
    let built = match shape {
        [outer, hole] => mid_ring(outer, hole, reach),
        [outer] => band_cut(outer, shape, spine_reach(min_width), min_width),
        _ => None,
    };
    if built.is_some() {
        return built;
    }
    let edges: Vec<Contour> = shape
        .iter()
        .filter_map(|c| {
            let mut c = c.clone();
            c.push(*c.first()?);
            Some(c)
        })
        .collect();
    let edge_refs: Vec<&[[f64; 2]]> = edges.iter().map(Vec::as_slice).collect();
    let index = NearIndex::new(&edge_refs, reach);
    let length = |c: &Contour| -> f64 {
        c.windows(2)
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum()
    };
    let polyline = |c: &Contour, closed: bool| {
        let mut path = BezPath::new();
        path.move_to(Point::new(c[0][0], c[0][1]));
        for q in &c[1..] {
            path.line_to(Point::new(q[0], q[1]));
        }
        if closed {
            path.close_path();
        }
        path
    };
    let line = centre
        .iter()
        .filter(|c| c.len() >= 2 && c.iter().all(|p| index.near(*p)))
        .max_by(|a, b| length(a).total_cmp(&length(b)));
    match line {
        Some(c) => Some(polyline(c, false)),
        None => shape
            .first()
            .filter(|c| c.len() >= 3)
            .map(|c| polyline(c, true)),
    }
}

/// The ring halfway between the ring `outer` and the ring `hole` inside
/// it: for points along `outer` (its vertices and points at most a
/// quarter `reach` apart), the midpoint to the nearest point of `hole`.
/// `None` unless it is proven to run inside the band: every such pair at
/// most `reach` apart, and the middle about as long as the two rings on
/// average.
fn mid_ring(outer: &[[f64; 2]], hole: &[[f64; 2]], reach: f64) -> Option<BezPath> {
    if outer.len() < 3 || hole.len() < 3 {
        return None;
    }
    let ring_len = |r: &[[f64; 2]]| -> f64 {
        (0..r.len())
            .map(|k| {
                let (a, b) = (r[k], r[(k + 1) % r.len()]);
                (b[0] - a[0]).hypot(b[1] - a[1])
            })
            .sum()
    };
    let nearest = |p: [f64; 2]| -> [f64; 2] {
        let mut best = (f64::INFINITY, hole[0]);
        for k in 0..hole.len() {
            let (a, b) = (hole[k], hole[(k + 1) % hole.len()]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let q = [a[0] + dx * t, a[1] + dy * t];
            let d = (p[0] - q[0]).hypot(p[1] - q[1]);
            if d < best.0 {
                best = (d, q);
            }
        }
        best.1
    };
    let step = (reach / 4.0).max(1e-3);
    let n = outer.len();
    let mut mids: Vec<Point> = Vec::new();
    for k in 0..n {
        let (a, b) = (outer[k], outer[(k + 1) % n]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let parts = (dx.hypot(dy) / step).ceil().max(1.0) as usize;
        for m in 0..parts {
            let t = m as f64 / parts as f64;
            let p = [a[0] + dx * t, a[1] + dy * t];
            let q = nearest(p);
            if (p[0] - q[0]).hypot(p[1] - q[1]) > reach {
                return None;
            }
            let mid = Point::new((p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0);
            // A point on the straight run of the two before it says
            // nothing new.
            if mids.len() >= 2 {
                let (u, v) = (mids[mids.len() - 2], mids[mids.len() - 1]);
                if (v - u).cross(mid - v).abs() < 1e-12 * (1.0 + (v - u).hypot2()) {
                    mids.pop();
                }
            }
            if mids.last() != Some(&mid) {
                mids.push(mid);
            }
        }
    }
    if mids.len() < 3 {
        return None;
    }
    let mid_len: f64 = mids.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>()
        + mids[mids.len() - 1].distance(mids[0]);
    let average = (ring_len(outer) + ring_len(hole)) / 2.0;
    if (mid_len - average).abs() > (0.05 * average).max(4.0 * reach) {
        return None;
    }
    let mut path = BezPath::new();
    path.move_to(mids[0]);
    for p in &mids[1..] {
        path.line_to(*p);
    }
    path.close_path();
    Some(path)
}

/// The parts of the stroked centre lines `centre` that do not lie on the
/// edge of the fill `fill` (spurs and tails drawn in a subpath that also
/// encloses area), cut as open pieces. The parts on the edge are cut by
/// the fill's ring already, so they are left out.
///
/// Outside the fill every part is cut: there the stroke is all that shows.
/// Inside it only a tail is cut, a part with an end inside the fill. A
/// loop or a chord from edge to edge inside the fill is the edge of a
/// subpath hidden under the fill (a square nested in a square of the same
/// direction is one filled square); cutting it would cut the piece apart.
///
/// Rounding of the booleans can leave a part a hair off the edge; one
/// whose every vertex and segment middle lies within `tolerance` of the
/// edge is the edge too.
fn spurs(centre: &[Contour], fill: &[Vec<Contour>], tolerance: f64) -> Vec<BezPath> {
    use i_overlay::float::clip::FloatClip;
    use i_overlay::string::clip::ClipRule;
    if centre.is_empty() || fill.is_empty() {
        return Vec::new();
    }
    let centre = for_overlay(centre).into_owned();
    let shapes: Vec<Vec<Contour>> = (fill.iter())
        .map(|shape| for_overlay(shape).into_owned())
        .collect();
    let edges: Vec<Contour> = shapes
        .iter()
        .flatten()
        .filter_map(|c| {
            let mut c = c.clone();
            c.push(*c.first()?);
            Some(c)
        })
        .collect();
    let edges: Vec<&[[f64; 2]]> = edges.iter().map(Vec::as_slice).collect();
    // Built once: every part asks it.
    let index = NearIndex::new(&edges, tolerance);
    // A segment whose ends and middle all lie on the edge is the edge.
    // Looked at segment by segment: i_overlay hands back a tail and the
    // stretch of edge it runs into as one string.
    let on_edge = |a: [f64; 2], b: [f64; 2]| {
        index.near(a) && index.near(b) && index.near([(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0])
    };
    let clip = |invert: bool| {
        // The edge is never part of the result. With `invert`, i_overlay
        // turns `boundary_included` around (true leaves the edge out of
        // the outside part; pinned by a test).
        let rule = ClipRule {
            invert,
            boundary_included: invert,
        };
        let segments: Vec<Contour> = centre
            .clip_by_as::<i64>(&shapes, OverlayFill::NonZero, rule)
            .iter()
            .flat_map(|p| p.windows(2))
            .filter(|w| !on_edge(w[0], w[1]))
            .map(|w| w.to_vec())
            .collect();
        chain_once(&segments)
    };
    let free_end = |p: &Contour| {
        let (first, last) = (p[0], p[p.len() - 1]);
        first != last && (!index.near(first) || !index.near(last))
    };
    let inside = clip(false).into_iter().filter(free_end);
    clip(true)
        .into_iter()
        .chain(inside)
        .filter(|p| {
            let length: f64 = p
                .windows(2)
                .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                .sum();
            length >= tolerance
        })
        .map(|p| {
            let mut path = BezPath::new();
            path.move_to(Point::new(p[0][0], p[0][1]));
            for q in &p[1..] {
                path.line_to(Point::new(q[0], q[1]));
            }
            path
        })
        .collect()
}

/// The segments of `parts`, each cut once (a line drawn out and back
/// along itself gives its segments twice), joined again into polylines:
/// a polyline runs on through every point where exactly two segments
/// meet. Points are matched to 1e-6 mm, far below the booleans' rounding
/// that the clip kept apart anyway.
fn chain_once(parts: &[Contour]) -> Vec<Contour> {
    use std::collections::{BTreeMap, BTreeSet};
    let key = |p: [f64; 2]| ((p[0] * 1e6).round() as i64, (p[1] * 1e6).round() as i64);
    let mut points: BTreeMap<(i64, i64), [f64; 2]> = BTreeMap::new();
    let mut segments: BTreeSet<((i64, i64), (i64, i64))> = BTreeSet::new();
    for part in parts {
        for w in part.windows(2) {
            let (a, b) = (key(w[0]), key(w[1]));
            if a == b {
                continue;
            }
            points.entry(a).or_insert(w[0]);
            points.entry(b).or_insert(w[1]);
            segments.insert((a.min(b), a.max(b)));
        }
    }
    let mut ends: BTreeMap<(i64, i64), Vec<(i64, i64)>> = BTreeMap::new();
    for &(a, b) in &segments {
        ends.entry(a).or_default().push(b);
        ends.entry(b).or_default().push(a);
    }
    let mut used: BTreeSet<((i64, i64), (i64, i64))> = BTreeSet::new();
    let mut out = Vec::new();
    // Start at the points where a polyline must end, then at what is left
    // (closed loops).
    let starts: Vec<(i64, i64)> = ends
        .iter()
        .filter(|(_, n)| n.len() != 2)
        .map(|(k, _)| *k)
        .chain(ends.keys().copied())
        .collect();
    for start in starts {
        while let Some(&next) = ends[&start]
            .iter()
            .find(|n| !used.contains(&(start.min(**n), start.max(**n))))
        {
            let mut line = vec![points[&start]];
            let (mut at, mut to) = (start, next);
            loop {
                used.insert((at.min(to), at.max(to)));
                line.push(points[&to]);
                let n = &ends[&to];
                if n.len() != 2 {
                    break;
                }
                match n
                    .iter()
                    .find(|m| !used.contains(&(to.min(**m), to.max(**m))))
                {
                    Some(&m) => {
                        at = to;
                        to = m;
                    }
                    None => break,
                }
            }
            out.push(line);
        }
    }
    out
}

/// A shape that is wide on average but thin along part of its length,
/// split into the parts a knife cuts differently ([`split_necks`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Necks {
    /// What is left without the necks: shapes (an outer contour and its
    /// holes) cut as rings. Each closes across the mouths of its necks,
    /// and none runs out and back on itself ([`hairs`]).
    pub wide: Vec<Vec<Contour>>,
    /// Every neck.
    pub necks: Vec<Neck>,
}

impl Necks {
    /// Without its necks the shape is cut as several pieces. It may stay one:
    /// a neck can also be a thin side of a hole.
    fn falls_apart(&self, min_width: f64) -> bool {
        let cut = |s: &&Vec<Contour>| mean_width(std::slice::from_ref(*s)) >= min_width;
        self.wide.iter().filter(cut).count() > 1
    }
}

/// One neck of a shape ([`split_necks`]).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Neck {
    /// Its outer contour.
    pub contour: Contour,
    /// Where it meets the wide rest of the shape: two for a bar, three or
    /// more for a branched neck.
    pub mouths: usize,
}

/// The necks of `shape` (an outer contour and its holes, from the fill
/// boolean): the parts narrower than `min_width` that join wider parts at
/// both ends, like the bar of a dumbbell or a thin stretch of a frame.
/// Both edges of a neck lie inside the blade's swing, so they are never
/// both cut: a stroked neck is cut once, along its spine, and a fill-only
/// one is dropped as a sliver. The wide parts stay rings.
///
/// The thin parts are what an opening leaves out: the shape shrunk by half
/// of `min_width` and grown back with round corners keeps everything a
/// disc of that width fits into, and the difference is the rest. That
/// rest is also the tip of every corner sharper than a right angle and a
/// thin tail with a free end. Only a part that meets the wide rest in
/// two places or more (its mouths) is a neck: a bar between two wide
/// parts, or a branched neck joining three or more ("Y", "T", star),
/// which is cut along its skeleton ([`neck_cut`]). A tip or tail meets it
/// once and stays part of the ring, as before.
///
/// The opening is paid only when the shape may have a thin part: a
/// convex shape has none, and a shape whose edge never faces itself
/// across the material closer than `min_width` ([`has_thin_part`]) has
/// none either.
///
/// `None` when the shape has no neck, and when the opening fails.
pub(crate) fn split_necks(shape: &[Contour], min_width: f64, tolerance: f64) -> Option<Necks> {
    necks_of(shape, min_width, tolerance, true)
}

/// [`split_necks`], with the cheap [`has_thin_part`] test first when
/// `precheck` (always, outside the tests that prove it changes nothing).
fn necks_of(shape: &[Contour], min_width: f64, tolerance: f64, precheck: bool) -> Option<Necks> {
    use i_overlay::mesh::float::outline::offset::OutlineOffset;
    use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};
    let shape = &*for_overlay(shape);
    let half = min_width / 2.0;
    if !(half.is_finite() && half > tolerance) || shape.first().is_none_or(|c| c.len() < 3) {
        return None;
    }
    // A convex shape has no neck: any thin part of it is a tip. Cheap to
    // tell, and it spares the opening for dots, discs and plain blocks.
    if let [outer] = shape
        && is_convex(outer)
    {
        return None;
    }
    if precheck && !has_thin_part(shape, min_width) {
        return None;
    }
    // Round joins of segments no longer than a tenth of the radius.
    let style = |offset: f64| OutlineStyle::new(offset).line_join(LineJoin::Round(0.1));
    #[cfg(test)]
    tests::NECK_OPENINGS.with(|c| c.set(c.get() + 1));
    let source: Vec<Vec<Contour>> = vec![shape.to_vec()];
    let shrunk = source.outline_as::<i64>(&style(-half));
    // Thin everywhere: that is a sliver or a hairline, not a neck. And
    // taking a neck away splits the shape or opens one of its holes, so
    // the shrunk shape is one piece with as many holes only without one.
    // Tips and tails vanish without a trace: most shapes stop here.
    if shrunk.is_empty() || (shrunk.len() == 1 && shrunk[0].len() == shape.len()) {
        return None;
    }
    let opened: Vec<Contour> = shrunk
        .outline_as::<i64>(&style(half))
        .into_iter()
        .flatten()
        .collect();
    let mut options = OverlayOptions::<f64>::default();
    options.min_output_area = tolerance * tolerance;
    let subj = shape.to_vec();
    let thin = FloatOverlay::with_subj_and_clip_custom(&subj, &opened, options, Solver::default())
        .overlay(OverlayRule::Difference, OverlayFill::NonZero);
    // The shape's own edge, to tell edge from mouth.
    let mut edge = flatcraft_path::grid::SegmentGrid::default();
    for c in shape {
        for k in 0..c.len() {
            let (a, b) = (c[k], c[(k + 1) % c.len()]);
            edge.insert(Point::new(a[0], a[1]), Point::new(b[0], b[1]), 0);
        }
    }
    let necks: Vec<Neck> = thin
        .into_iter()
        .filter(|part| part.len() == 1)
        .filter_map(|mut part| {
            let mouths = mouths(&part[0], &edge);
            (mouths >= 2).then(|| Neck {
                contour: part.swap_remove(0),
                mouths,
            })
        })
        .collect();
    if necks.is_empty() {
        return None;
    }
    let cut: Vec<Contour> = necks.iter().map(|n| n.contour.clone()).collect();
    let wide = shape_without(shape, &cut, tolerance)
        .into_iter()
        .flat_map(|s| hairs::without_hairs(s, tolerance * tolerance))
        .collect();
    Some(Necks { wide, necks })
}

/// `shape` without `cut`, as shapes. The boolean rounds, so where `cut`
/// runs along the edge of `shape` a hair can stay
/// (see [`hairs::without_hairs`]).
fn shape_without(shape: &[Contour], cut: &[Contour], tolerance: f64) -> Vec<Vec<Contour>> {
    let mut options = OverlayOptions::<f64>::default();
    options.min_output_area = tolerance * tolerance;
    let (subj, cut) = (
        for_overlay(shape).into_owned(),
        for_overlay(cut).into_owned(),
    );
    FloatOverlay::with_subj_and_clip_custom(&subj, &cut, options, Solver::default())
        .overlay(OverlayRule::Difference, OverlayFill::NonZero)
        .into_iter()
        .map(|s| s.into_iter().filter(|c| c.len() >= 3).collect::<Vec<_>>())
        .filter(|s: &Vec<Contour>| !s.is_empty())
        .collect()
}

/// True when the edge of `shape` (an outer contour and its holes) faces
/// itself across the material closer than
/// `min_width` somewhere: a vertex and a point of another edge that lie
/// more than twice `min_width` apart along the edge (or on different
/// contours), with the straight line between them leaving the vertex into
/// the material and meeting the other edge from the material's side.
///
/// Every neck has such a pair: the nearest points of two edges that do
/// not cross lie at a vertex of one of them, and the two sides of a neck
/// lie far apart along the edge (round a wide part). A sharp tip has one
/// too (the opening then finds it is no neck). The empty wedge between
/// two scallops of a weld of discs does not count: the line runs outside.
/// Broken coordinates count as thin, so the opening decides as before.
///
/// Precondition: the hole contours run the other way round than the
/// outer one, as i_overlay's booleans give them (the material lies on
/// the same side, left or right, of every edge; the side is read from the
/// outer contour's direction). Every caller passes a shape from such a
/// boolean.
///
/// A miss would cost the cut, not safety: the shape would stay one ring,
/// cut along both edges of its thin bar, as before Task 22c, with both
/// cuts inside the blade's swing. The property test
/// `the_thin_part_test_never_changes_the_necks` checks that it gives the
/// same necks as the opening alone on random dumbbells, frames and
/// branched shapes.
fn has_thin_part(shape: &[Contour], min_width: f64) -> bool {
    struct E {
        a: [f64; 2],
        b: [f64; 2],
        contour: usize,
        /// Where the edge starts along its contour, mm.
        at: f64,
        len: f64,
        /// The edge before this one in its contour.
        prev: usize,
    }
    let Some(outer) = shape.first() else {
        return false;
    };
    // +1 when the material lies on the left of every edge.
    let side = if signed_area(outer) >= 0.0 { 1.0 } else { -1.0 };
    let mut edges: Vec<E> = Vec::new();
    let mut perimeter: Vec<f64> = Vec::new();
    let mut grid = flatcraft_path::grid::SegmentGrid::default();
    for (ci, c) in shape.iter().enumerate() {
        let first = edges.len();
        let n = c.len();
        let mut at = 0.0;
        for k in 0..n {
            let (a, b) = (c[k], c[(k + 1) % n]);
            let len = (b[0] - a[0]).hypot(b[1] - a[1]);
            grid.insert(Point::new(a[0], a[1]), Point::new(b[0], b[1]), edges.len());
            edges.push(E {
                a,
                b,
                contour: ci,
                at,
                len,
                prev: first + (k + n - 1) % n,
            });
            at += len;
        }
        if !at.is_finite() {
            return true;
        }
        perimeter.push(at);
    }
    let cross = |u: [f64; 2], v: [f64; 2]| u[0] * v[1] - u[1] * v[0];
    let far_along = 2.0 * min_width;
    for (ei, e) in edges.iter().enumerate() {
        let v = e.a;
        let p = &edges[e.prev];
        let d_in = [v[0] - p.a[0], v[1] - p.a[1]];
        let d_out = [e.b[0] - v[0], e.b[1] - v[1]];
        let convex = side * cross(d_in, d_out) >= 0.0;
        for tag in grid.tags_within(Point::new(v[0], v[1]), min_width) {
            if tag == ei || tag == e.prev {
                continue;
            }
            let f = &edges[tag];
            let (dx, dy) = (f.b[0] - f.a[0], f.b[1] - f.a[1]);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((v[0] - f.a[0]) * dx + (v[1] - f.a[1]) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if f.contour == e.contour {
                let along = (e.at - (f.at + t * f.len)).abs();
                if along.min(perimeter[e.contour] - along) < far_along {
                    continue;
                }
            }
            let q = [f.a[0] + dx * t, f.a[1] + dy * t];
            let u = [q[0] - v[0], q[1] - v[1]];
            if u[0].hypot(u[1]) < 1e-9 {
                // The edge touches itself: a pinch.
                return true;
            }
            // From the material's side of the other edge.
            let at_q = side * cross([dx, dy], [v[0] - f.a[0], v[1] - f.a[1]]) > 0.0;
            // Into the material at the vertex.
            let (l_in, l_out) = (side * cross(d_in, u) > 0.0, side * cross(d_out, u) > 0.0);
            let at_v = if convex { l_in && l_out } else { l_in || l_out };
            if at_q && at_v {
                return true;
            }
        }
    }
    false
}

/// The signed area of the closed contour `c` (positive when it runs
/// counter-clockwise, y up).
fn signed_area(c: &[[f64; 2]]) -> f64 {
    let n = c.len();
    (0..n)
        .map(|k| {
            let (a, b) = (c[k], c[(k + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

/// True when the closed contour `c` turns the same way at every vertex
/// (straight runs and repeated points allowed).
fn is_convex(c: &[[f64; 2]]) -> bool {
    let n = c.len();
    let mut sign = 0.0f64;
    for k in 0..n {
        let (a, b, d) = (c[k], c[(k + 1) % n], c[(k + 2) % n]);
        let cross = (b[0] - a[0]) * (d[1] - b[1]) - (b[1] - a[1]) * (d[0] - b[0]);
        if cross != 0.0 {
            if sign != 0.0 && cross.signum() != sign {
                return false;
            }
            sign = cross.signum();
        }
    }
    true
}

/// How far a point of a thin part may lie from the shape's own edge and
/// still be on it, mm: far below any neck the cut tolerance lets through,
/// far above the rounding of the booleans.
const NECK_EDGE_MM: f64 = 1e-4;

/// A mouth shorter than this is rounding noise where the opening meets
/// the shape's edge, mm.
const MOUTH_MIN_MM: f64 = 1e-3;

/// How many mouths the closed `part` has: stretches of its edge, longer
/// than [`MOUTH_MIN_MM`], that do not lie on the shape's own edge `edge`
/// (there it meets the wide rest of the shape).
fn mouths(part: &[[f64; 2]], edge: &flatcraft_path::grid::SegmentGrid) -> usize {
    let n = part.len();
    if n < 3 {
        return 0;
    }
    // Per edge of the part: its length when it is a mouth, else None.
    let mouth: Vec<Option<f64>> = (0..n)
        .map(|k| {
            let (a, b) = (part[k], part[(k + 1) % n]);
            let mid = Point::new((a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0);
            let on_edge = edge.nearest(mid, |_| true, NECK_EDGE_MM, NECK_EDGE_MM) <= NECK_EDGE_MM;
            (!on_edge).then(|| (b[0] - a[0]).hypot(b[1] - a[1]))
        })
        .collect();
    // Start the walk on an edge of the shape: a part with none is all
    // mouth, and that is no neck.
    let Some(start) = mouth.iter().position(Option::is_none) else {
        return 0;
    };
    let mut count = 0;
    let mut run = 0.0;
    for k in 1..=n {
        match mouth[(start + k) % n] {
            Some(len) => run += len,
            None => {
                if run > MOUTH_MIN_MM {
                    count += 1;
                }
                run = 0.0;
            }
        }
    }
    count
}

/// A closed line whose fill is on average narrower than this is a
/// hairline and cut once, along its spine, mm: the knife's narrowest
/// feature (`min_width`, half the blade offset, see
/// [`crate::report::min_width_mm`]), at least the tolerance. Ruling M2-P3:
/// the hairline limit follows the minimum feature size.
pub fn hairline_mm(tolerance: f64, min_width: f64) -> f64 {
    min_width.max(tolerance)
}

/// One flattened piece of a line, and from each of its ends to the edge of
/// the stroke, on the left in the shoelace sense.
struct Piece {
    a: [f64; 2],
    b: [f64; 2],
    side_a: [f64; 2],
    side_b: [f64; 2],
}

/// The paint next to each flattened segment of `path`, `half` to each side,
/// and a triangle in each gap between two of them ([`wedge`]). Together with
/// kurbo's outline it is the whole stroke: that follows parallel curves, and
/// where the line turns tighter than `half` they run backwards and leave holes
/// that the paint covers. All are wound the same way.
///
/// The bands are square to the curve and not to its flattened pieces: else they
/// would reach past a flat end, by more the wider the stroke is.
fn bands(path: &BezPath, half: f64, tolerance: f64) -> Vec<Contour> {
    let mut out = Vec::new();
    for sub in subpaths(path.iter()) {
        let pieces = pieces(&sub, half, tolerance);
        for p in &pieces {
            let (a, b) = (p.a, p.b);
            let edge = |s: f64| {
                let (n, m) = (p.side_a, p.side_b);
                let (n, m) = ([s * n[0], s * n[1]], [s * m[0], s * m[1]]);
                (
                    [a[0] + n[0], a[1] + n[1]],
                    [b[0] + m[0], b[1] + m[1]],
                    crossing(a, n, b, m),
                )
            };
            let (left, right) = (edge(1.0), edge(-1.0));
            if left.2.is_none() && right.2.is_none() {
                // Counter-clockwise in the shoelace sense for every segment.
                out.push(vec![right.0, right.1, left.1, left.0]);
                continue;
            }
            for (edge_a, edge_b, crossing) in [left, right] {
                match crossing {
                    // The line turns tighter than the stroke is wide here: the
                    // paint between the two ends has the shape of a bow tie.
                    Some(at) => {
                        out.push(counter_clockwise([a, b, at]));
                        out.push(counter_clockwise([at, edge_b, edge_a]));
                    }
                    None => {
                        out.push(counter_clockwise([a, b, edge_b]));
                        out.push(counter_clockwise([a, edge_b, edge_a]));
                    }
                }
            }
        }
        out.extend(pieces.windows(2).filter_map(|w| wedge(&w[0], &w[1])));
        if sub.closed
            && let [first, .., last] = &pieces[..]
        {
            out.extend(wedge(last, first));
        }
    }
    out
}

/// The flattened pieces of `sub`, none without length.
fn pieces(sub: &Subpath, half: f64, tolerance: f64) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut from = sub.start;
    let mut add = |from: Point, el: PathEl| {
        let first = out.len();
        let mut a = [from.x, from.y];
        flatcraft_path::flatten::lines([PathEl::MoveTo(from), el], tolerance, |el| {
            if let PathEl::LineTo(p) = el
                && a != [p.x, p.y]
            {
                let b = [p.x, p.y];
                let side = beside(a, b, half);
                out.push(Piece {
                    a,
                    b,
                    side_a: side,
                    side_b: side,
                });
                a = b;
            }
        });
        let points: Vec<Point> = std::iter::once(from).chain(control_points(&el)).collect();
        let (Some(start), Some(end)) = (points.first(), points.last()) else {
            return;
        };
        // A straight line has the way of its piece already.
        if points.len() < 3 || first == out.len() {
            return;
        }
        // `side_b` of the one before and `side_a` of the one after are still
        // those of their pieces when a point is looked at.
        for i in first + 1..out.len() {
            if let Some(side) = between(&out[i - 1], &out[i], half) {
                out[i - 1].side_b = side;
                out[i].side_a = side;
            }
        }
        if let Some(to) = points.iter().find(|p| *p != start) {
            out[first].side_a = beside([start.x, start.y], [to.x, to.y], half);
        }
        if let (Some(back), Some(last)) = (points.iter().rev().find(|p| *p != end), out.last_mut())
        {
            last.side_b = beside([back.x, back.y], [end.x, end.y], half);
        }
    };
    for el in &sub.segments {
        add(from, *el);
        from = el.end_point().unwrap_or(from);
    }
    if sub.closed {
        add(from, PathEl::LineTo(sub.start));
    }
    out
}

/// From the point between two pieces of one curve to the edge, square to the
/// curve: exact on a circle. `None` in a cusp, where the curve turns back.
fn between(before: &Piece, after: &Piece, half: f64) -> Option<[f64; 2]> {
    let (n, m) = (before.side_b, after.side_a);
    if n[0] * m[0] + n[1] * m[1] <= 0.0 {
        return None;
    }
    let length = |p: &Piece| (p.b[0] - p.a[0]).hypot(p.b[1] - p.a[1]);
    // The shorter piece is nearer to the way of the curve at the point.
    let (u, v) = (length(after), length(before));
    let side = [n[0] * u + m[0] * v, n[1] * u + m[1] * v];
    let len = side[0].hypot(side[1]);
    Some([side[0] * half / len, side[1] * half / len])
}

/// From the line from `a` to `b` to its edge, `half` to the left in the
/// shoelace sense. The points are never the same.
fn beside(a: [f64; 2], b: [f64; 2], half: f64) -> [f64; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx.hypot(dy);
    [-dy * half / len, dx * half / len]
}

/// Where the way `n` from `a` and the way `m` from `b` cross, `None` if they do
/// not.
fn crossing(a: [f64; 2], n: [f64; 2], b: [f64; 2], m: [f64; 2]) -> Option<[f64; 2]> {
    let cross = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - p[1] * q[0];
    let to = [b[0] - a[0], b[1] - a[1]];
    let turn = cross(n, m);
    let (u, v) = (cross(to, m) / turn, cross(to, n) / turn);
    // Side by side they give no number, and that is in no range.
    let inside = (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v);
    inside.then(|| [a[0] + u * n[0], a[1] + u * n[1]])
}

/// A triangle wound counter-clockwise in the shoelace sense.
fn counter_clockwise([a, b, c]: [[f64; 2]; 3]) -> Contour {
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area < 0.0 {
        vec![a, c, b]
    } else {
        vec![a, b, c]
    }
}

/// The gap between the bands of two pieces that follow each other, on the
/// outside of the turn between them, up to the straight line between their
/// corners: all of it is paint, whatever the join. `None` where there is no gap,
/// as between the pieces of one curve, and where the line turns wider than the
/// stroke, there kurbo's outline is right: a piece is longer than the straight
/// line between the corners exactly when the radius is larger than half the
/// stroke.
fn wedge(before: &Piece, after: &Piece) -> Option<Contour> {
    let (at, n, m) = (after.a, before.side_b, after.side_a);
    let gap = (m[0] - n[0]).hypot(m[1] - n[1]);
    let length = |p: &Piece| (p.b[0] - p.a[0]).hypot(p.b[1] - p.a[1]);
    if length(before).min(length(after)) >= gap {
        return None;
    }
    // The outside is on the right of a turn to the left.
    let s = if n[0] * m[1] - n[1] * m[0] > 0.0 {
        -1.0
    } else {
        1.0
    };
    let corner = |n: [f64; 2]| [at[0] + s * n[0], at[1] + s * n[1]];
    Some(counter_clockwise([at, corner(n), corner(m)]))
}

/// One subpath: its start, its drawing segments and whether it is closed.
struct Subpath {
    start: Point,
    segments: Vec<PathEl>,
    closed: bool,
}

impl Subpath {
    fn new(start: Point) -> Self {
        Self {
            start,
            segments: Vec::new(),
            closed: false,
        }
    }

    fn elements(&self) -> impl Iterator<Item = PathEl> + '_ {
        std::iter::once(PathEl::MoveTo(self.start))
            .chain(self.segments.iter().copied())
            .chain(self.closed.then_some(PathEl::ClosePath))
    }

    /// Closed, or drawn back to its start within `CLOSE_TOLERANCE_MM`.
    fn ends_meet(&self) -> bool {
        self.closed
            || self
                .segments
                .last()
                .and_then(PathEl::end_point)
                .is_some_and(|end| end.distance(self.start) < CLOSE_TOLERANCE_MM)
    }

    /// The flattened points, from the start to the last drawn point.
    fn points(&self, tolerance: f64) -> Contour {
        let mut c: Contour = Vec::new();
        flatcraft_path::flatten::lines(self.elements(), tolerance, |el| match el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => c.push([p.x, p.y]),
            // `flatten` only emits moves, lines and closes.
            _ => {}
        });
        c
    }

    /// The flattened contour, closed implicitly as a fill does; `None`
    /// with fewer than three points.
    fn contour(&self, tolerance: f64) -> Option<Contour> {
        Some(self.points(tolerance)).filter(|c| c.len() >= 3)
    }
}

/// The points of a segment after the one it starts at.
fn control_points(el: &PathEl) -> impl Iterator<Item = Point> + use<> {
    let points = match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => [Some(p), None, None],
        PathEl::QuadTo(a, p) => [Some(a), Some(p), None],
        PathEl::CurveTo(a, b, p) => [Some(a), Some(b), Some(p)],
        PathEl::ClosePath => [None; 3],
    };
    points.into_iter().flatten()
}

/// The subpaths of `path`. The one place that knows where a subpath ends:
/// a move starts a new one, a close ends one, and drawing on after a close
/// starts again at the closed subpath's start, as in SVG. A move with
/// nothing drawn after it is no subpath.
fn subpaths(path: impl IntoIterator<Item = PathEl>) -> Vec<Subpath> {
    let mut out = Vec::new();
    let mut cur: Option<Subpath> = None;
    let mut start = Point::ORIGIN;
    for el in path {
        match el {
            PathEl::MoveTo(p) => {
                out.extend(cur.take().filter(|c| !c.segments.is_empty()));
                start = p;
                cur = Some(Subpath::new(p));
            }
            PathEl::ClosePath => {
                if let Some(mut c) = cur.take() {
                    c.closed = true;
                    out.push(c);
                }
            }
            _ => cur
                .get_or_insert_with(|| Subpath::new(start))
                .segments
                .push(el),
        }
    }
    out.extend(cur.filter(|c| !c.segments.is_empty()));
    out
}

/// The single cut of a closed hairline with the flattened vertices `ring`.
///
/// A hairline runs out and back along itself, so it has two ends where it
/// turns around (`hairline_ends`). They split the ring into two sides. The
/// cut is the spine through the middle: the midpoints of the two sides at
/// the same share of each side's length. Every choice is made from the
/// coordinates and from each vertex's own surroundings, and the midpoints
/// treat both sides alike, so the cut does not depend on where the ring
/// starts. A blunt end (a thin rectangle) starts at one of its corners,
/// half a width off the middle.
///
/// The spine is used only if it is proven to lie on the hairline: the two
/// sides are never more than two hairline widths apart at the same share,
/// and the spine is about half the ring long. Otherwise the two sides do
/// not run alike, and the longer side is cut instead: it is part of the
/// ring, so it is never more than the hairline's width off and never a
/// second cut.
///
/// `None` if the ring has no two clear ends (a loop without tips), or if
/// neither the spine nor one side covers the whole ring; it is then cut
/// as drawn, which leaves nothing uncut.
///
/// Returns the path and whether it is the proven spine (true) or one side
/// of the ring standing in for it (false); [`band_cut`] reads that.
fn spine_checked(ring: &[[f64; 2]], reach: f64) -> Option<(BezPath, bool)> {
    let mut ring = ring.to_vec();
    ring.dedup();
    if ring.len() > 1 && ring.first() == ring.last() {
        ring.pop();
    }
    let (i, j) = hairline_ends(&ring, reach)?;
    let (i, j) = (i.min(j), i.max(j));
    // Both sides, from the lower end to the upper end.
    let lo = if point_order(&ring[i], &ring[j]).is_le() {
        ring[i]
    } else {
        ring[j]
    };
    let mut sides = [
        ring[i..=j].to_vec(),
        ring[j..].iter().chain(&ring[..=i]).copied().collect(),
    ];
    for side in &mut sides {
        if side[0] != lo {
            side.reverse();
        }
    }
    let [a, b] = sides.map(Side::new);
    // Every vertex of either side gives one spine point.
    let mut shares: Vec<f64> = a.shares.iter().chain(&b.shares).copied().collect();
    shares.sort_by(f64::total_cmp);
    shares.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
    let mut together = true;
    let mut points: Vec<Point> = shares
        .iter()
        .map(|&u| {
            let (p, q) = (a.at(u), b.at(u));
            // The midpoint is at most half this far from the ring.
            together &= p.distance(q) <= 2.0 * reach;
            p.midpoint(q)
        })
        .collect();
    points.dedup();
    let length: f64 = points.windows(2).map(|w| w[0].distance(w[1])).sum();
    let half_ring = (a.length + b.length) / 2.0;
    let slack = (4.0 * reach).max(0.02 * half_ring);
    let proven = together && (length - half_ring).abs() <= slack;
    if !proven {
        // The longer side; equal sides go by their coordinates.
        let pick_a = a
            .length
            .total_cmp(&b.length)
            .then_with(|| {
                a.points
                    .iter()
                    .zip(&b.points)
                    .map(|(p, q)| point_order(p, q))
                    .find(|o| o.is_ne())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .is_ge();
        let side = if pick_a { a } else { b };
        // One side stands for the whole ring only if the rest of the ring
        // runs along it. If not (the ends were picked at the apex of a
        // narrow "V", so each side is one arm), cutting it would leave
        // the other part uncut: the ring is cut as drawn.
        if !all_near(ring_samples(&ring, reach), &side.points, 2.0 * reach) {
            return None;
        }
        points = side.points.iter().map(|p| Point::new(p[0], p[1])).collect();
    }
    let mut path = BezPath::new();
    path.move_to(*points.first()?);
    for p in &points[1..] {
        path.line_to(*p);
    }
    Some((path, proven))
}

/// The one cut of a closed thin band `ring` (a hairline, a neck, a
/// sliver) whose area is `area` (its contours, from the fill boolean):
/// the proven [`spine_checked`] when its two sides run alike. When they do not,
/// the band may branch (a "Y", "T", "X" or star): if its skeleton has a
/// junction, it is cut once along the skeleton ([`skeleton_cut`]).
/// Otherwise what [`spine_checked`] gives (one side, or `None`).
fn band_cut(ring: &[[f64; 2]], area: &[Contour], reach: f64, min_width: f64) -> Option<BezPath> {
    match spine_checked(ring, reach) {
        Some((path, true)) => Some(path),
        other => skeleton_cut(area, min_width, true).or(other.map(|(path, _)| path)),
    }
}

/// The one cut along the middle of the thin shape `area` (contours, read
/// even-odd): its skeleton ([`flatcraft_path::skeleton`]), branches
/// joined straightest through each junction, free ends run on to the
/// edge (the tip of an arm, or the mouth where a neck meets a wide part).
/// With `branched`, `None` unless the skeleton has a junction. `None`
/// too when the shape is wider than the knife's narrowest feature
/// anywhere or has no skeleton.
///
/// An arm shorter than the prune length (3 times the narrowest feature,
/// `SkeletonOptions::PRUNE_HALF_WIDTHS` with the width as the half width)
/// is dropped with the spurs: the skeleton cannot tell it from the corner
/// forks of a blunt end, and it is so short that the blade's own swing
/// round the junction covers most of it.
fn skeleton_cut(area: &[Contour], min_width: f64, branched: bool) -> Option<BezPath> {
    use flatcraft_path::skeleton::{SkeletonOptions, skeleton};
    let width = min_width.max(HAIRLINE_MM);
    #[cfg(test)]
    tests::SKELETONS.with(|c| c.set(c.get() + 1));
    // The band is narrower than `width`, so half of it would do along an
    // arm. But a junction is wider than its arms: where n arms of width w
    // meet, the widest disc has a radius of (w / 2) / sin(180 deg / n),
    // 0.58 w for a "Y", 0.71 w for a "T" or an "X", 0.85 w for a star of
    // five. And a hairline is narrower than `width` only on average. The
    // full width as the half width (a margin of 2) keeps all of those; a
    // wide part is still refused (it is never handed over: necks and
    // hairlines only).
    let s = skeleton(area, &SkeletonOptions::new(width)).ok()?;
    if branched && s.junctions.is_empty() {
        return None;
    }
    let mut path = BezPath::new();
    for line in s.joined() {
        if line.len() < 2 {
            continue;
        }
        let closed = line.len() > 2 && line.first() == line.last();
        path.move_to(Point::new(line[0][0], line[0][1]));
        let n = if closed { line.len() - 1 } else { line.len() };
        for q in &line[1..n] {
            path.line_to(Point::new(q[0], q[1]));
        }
        if closed {
            path.close_path();
        }
    }
    (!path.elements().is_empty()).then_some(path)
}

/// The one cut of the neck `neck`: a band with two mouths along its
/// spine ([`band_cut`]), a branched one (three mouths or more) along its
/// skeleton.
pub(crate) fn neck_cut(neck: &Neck, min_width: f64) -> Option<BezPath> {
    let area = std::slice::from_ref(&neck.contour);
    if neck.mouths == 2 {
        band_cut(&neck.contour, area, spine_reach(min_width), min_width)
    } else {
        skeleton_cut(area, min_width, false)
    }
}

/// The vertices of the closed `ring` and points along each of its edges,
/// the closing edge too, at most `step` apart. A long edge between
/// two vertices must be covered as well as the vertices. The points are
/// made one at a time as they are used, so a long ring needs no buffer.
fn ring_samples(ring: &[[f64; 2]], step: f64) -> impl Iterator<Item = [f64; 2]> + '_ {
    let n = ring.len();
    (0..n).flat_map(move |k| {
        let (a, b) = (ring[k], ring[(k + 1) % n]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let parts = (dx.hypot(dy) / step).ceil().max(1.0) as usize;
        (0..parts).map(move |m| {
            let t = m as f64 / parts as f64;
            [a[0] + dx * t, a[1] + dy * t]
        })
    })
}

/// Whether every one of `points` lies within `reach` of the polyline
/// `line`. The line's segments are sorted into a grid of cells two
/// `reach` wide, so each point is compared only with the segments near it.
fn all_near(points: impl IntoIterator<Item = [f64; 2]>, line: &[[f64; 2]], reach: f64) -> bool {
    all_near_lines(points, &[line], reach)
}

/// [`all_near`] for several polylines: every point lies within `reach` of
/// one of `lines`.
fn all_near_lines(
    points: impl IntoIterator<Item = [f64; 2]>,
    lines: &[&[[f64; 2]]],
    reach: f64,
) -> bool {
    let index = NearIndex::new(lines, reach);
    points.into_iter().all(|p| index.near(p))
}

/// The segments of some polylines sorted into a grid of cells two `reach`
/// wide, built once, for asking of many points whether they lie within
/// `reach` of a line.
struct NearIndex<'a> {
    lines: &'a [&'a [[f64; 2]]],
    reach: f64,
    cell: f64,
    grid: std::collections::HashMap<(i64, i64), Vec<(usize, usize)>>,
}

/// How many marks the lines of a [`NearIndex`] get for their length: 20 m of
/// them at a reach of 0.01 mm.
const MOST_MARKS: f64 = 2_000_000.0;

impl<'a> NearIndex<'a> {
    fn new(lines: &'a [&'a [[f64; 2]]], reach: f64) -> Self {
        let long = lines.iter().flat_map(|l| l.windows(2));
        let long: f64 = long
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum();
        // Larger cells find the same lines, they only look at more of them.
        let cell = (2.0 * reach).max(2.0 * long / MOST_MARKS);
        let mut index = Self {
            lines,
            reach,
            cell,
            grid: std::collections::HashMap::new(),
        };
        for (l, line) in lines.iter().enumerate() {
            for (k, w) in line.windows(2).enumerate() {
                let (dx, dy) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
                // A mark every half cell: the nearest mark to any point of
                // the segment is a quarter cell away, so a point within
                // `reach` of the segment finds it in its own cell or a
                // neighbour.
                let marks = (dx.hypot(dy) / (cell / 2.0)).ceil().max(1.0) as usize;
                for m in 0..=marks {
                    let t = m as f64 / marks as f64;
                    let key = index.key(w[0][0] + dx * t, w[0][1] + dy * t);
                    let cells = index.grid.entry(key).or_default();
                    if cells.last() != Some(&(l, k)) {
                        cells.push((l, k));
                    }
                }
            }
        }
        index
    }

    fn key(&self, x: f64, y: f64) -> (i64, i64) {
        (
            (x / self.cell).floor() as i64,
            (y / self.cell).floor() as i64,
        )
    }

    /// True if `p` lies within `reach` of one of the lines.
    fn near(&self, p: [f64; 2]) -> bool {
        let distance = |(l, k): (usize, usize)| {
            let (a, b) = (self.lines[l][k], self.lines[l][k + 1]);
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let len2 = dx * dx + dy * dy;
            let t = if len2 > 0.0 {
                (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (p[0] - a[0] - dx * t).hypot(p[1] - a[1] - dy * t)
        };
        let (cx, cy) = self.key(p[0], p[1]);
        (-1..=1).any(|ox| {
            (-1..=1).any(|oy| {
                self.grid
                    .get(&(cx + ox, cy + oy))
                    .is_some_and(|near| near.iter().any(|&k| distance(k) <= self.reach))
            })
        })
    }
}

/// Indices of the two ends of a closed hairline: the two vertices where
/// the ring turns around most sharply. The farthest two vertices would be
/// wrong for a hairline bent by more than half a turn (a "C").
///
/// The turn at a vertex is measured between the two points a short way
/// (two hairline widths, at most a quarter of the ring) along the ring to
/// either side, so a blunt or rounded end counts like a pointed one and
/// jitter does not. The first end is the sharpest turn; the second is the
/// sharpest one at least a quarter of the ring away from it. Equal turns
/// go by coordinates. Each turn is measured by walking from its own
/// vertex, so the answer does not depend on where the ring starts.
///
/// `None` if either end turns by less than 120 degrees: the ring has no
/// two clear ends.
fn hairline_ends(ring: &[[f64; 2]], reach: f64) -> Option<(usize, usize)> {
    /// Cosine of the angle between the two arms at an end that turns by
    /// 120 degrees.
    const CLEAR_END: f64 = 0.5;
    let n = ring.len();
    if n < 2 {
        return None;
    }
    let step = |k: usize| {
        let (p, q) = (ring[k], ring[(k + 1) % n]);
        (q[0] - p[0]).hypot(q[1] - p[1])
    };
    // Length along the ring from vertex 0 to every vertex.
    let mut along = Vec::with_capacity(n);
    let mut total = 0.0;
    for k in 0..n {
        along.push(total);
        total += step(k);
    }
    let reach = (2.0 * reach).min(total / 4.0);
    if reach <= 0.0 {
        return None;
    }
    // The point `reach` along the ring from vertex `k`, forwards or back,
    // relative to the vertex. The walk stops after `MAX_ARM_STEPS`
    // vertices: in a tiny ring (reach a quarter of the ring) or a long run
    // of repeated vertices, every vertex would otherwise walk most of the
    // ring, O(n^2) in all. A stopped arm ends at the vertex it reached; on
    // a run of copies that is no direction, so no end there.
    const MAX_ARM_STEPS: usize = 64;
    let arm = |k: usize, forwards: bool| {
        let mut left = reach;
        let mut at = k;
        for _ in 0..MAX_ARM_STEPS {
            let next = if forwards {
                (at + 1) % n
            } else {
                (at + n - 1) % n
            };
            let len = step(if forwards { at } else { next });
            if len >= left && len > 0.0 {
                let t = left / len;
                let (p, q) = (ring[at], ring[next]);
                return [
                    p[0] + (q[0] - p[0]) * t - ring[k][0],
                    p[1] + (q[1] - p[1]) * t - ring[k][1],
                ];
            }
            left -= len;
            at = next;
        }
        [ring[at][0] - ring[k][0], ring[at][1] - ring[k][1]]
    };
    // How sharply the ring turns around at every vertex: the cosine of
    // the angle between its two arms, 1 where it folds back onto itself.
    let sharp: Vec<f64> = (0..n)
        .map(|k| {
            let (f, b) = (arm(k, true), arm(k, false));
            let norm = f[0].hypot(f[1]) * b[0].hypot(b[1]);
            if norm > 0.0 {
                (f[0] * b[0] + f[1] * b[1]) / norm
            } else {
                // Both arms end on the vertex: no direction, no end.
                -1.0
            }
        })
        .collect();
    let sharpest = |allowed: &dyn Fn(usize) -> bool| {
        (0..n).filter(|&k| allowed(k)).max_by(|&a, &b| {
            sharp[a]
                .total_cmp(&sharp[b])
                .then(point_order(&ring[a], &ring[b]))
        })
    };
    let first = sharpest(&|_| true)?;
    let second = sharpest(&|k| {
        let d = (along[k] - along[first]).abs();
        d.min(total - d) >= total / 4.0
    })?;
    (sharp[first] >= CLEAR_END && sharp[second] >= CLEAR_END).then_some((first, second))
}

/// One side of a hairline with, for every vertex, its share of the side's
/// length (0 at the first vertex, 1 at the last).
struct Side {
    points: Contour,
    shares: Vec<f64>,
    length: f64,
}

impl Side {
    fn new(points: Contour) -> Self {
        let mut shares = Vec::with_capacity(points.len());
        let mut length = 0.0;
        shares.push(0.0);
        for w in points.windows(2) {
            length += (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
            shares.push(length);
        }
        for s in &mut shares {
            // A side without length is one point; every share is its start.
            *s = if length > 0.0 { *s / length } else { 0.0 };
        }
        if let Some(last) = shares.last_mut().filter(|_| length > 0.0) {
            *last = 1.0;
        }
        Self {
            points,
            shares,
            length,
        }
    }

    /// The point at share `u` of the side's length.
    fn at(&self, u: f64) -> Point {
        let point = |k: usize| Point::new(self.points[k][0], self.points[k][1]);
        // The first vertex with a share of `u` or more.
        let k = self.shares.partition_point(|s| *s < u);
        if k == 0 {
            return point(0);
        }
        if k >= self.points.len() {
            return point(self.points.len() - 1);
        }
        let (s0, s1) = (self.shares[k - 1], self.shares[k]);
        let t = if s1 > s0 { (u - s0) / (s1 - s0) } else { 1.0 };
        point(k - 1).lerp(point(k), t)
    }
}

fn point_order(a: &[f64; 2], b: &[f64; 2]) -> std::cmp::Ordering {
    a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1]))
}

/// Mean width of boolean result shapes: twice their area over the length
/// of all their edges (holes included). A strip of length `l` and width
/// `w` has area `l w` and about `2 l` of edge, so this is `w`; a triangle
/// of height `h` over a long base gives `h / 2`. Zero without shapes.
fn mean_width(shapes: &[Vec<Contour>]) -> f64 {
    let mut area = 0.0;
    let mut edge = 0.0;
    for shape in shapes {
        let mut signed = 0.0;
        for c in shape {
            let n = c.len();
            for i in 0..n {
                let (a, b) = (c[i], c[(i + 1) % n]);
                signed += a[0] * b[1] - b[0] * a[1];
                edge += (b[0] - a[0]).hypot(b[1] - a[1]);
            }
        }
        // Holes run against their outer edge, so they subtract.
        area += (signed / 2.0).abs();
    }
    if edge > 0.0 { 2.0 * area / edge } else { 0.0 }
}

fn fill_rule(rule: FillRule) -> OverlayFill {
    match rule {
        FillRule::NonZero => OverlayFill::NonZero,
        FillRule::EvenOdd => OverlayFill::EvenOdd,
    }
}

/// How far from 0,0 a point may be, mm: twice as far as any object, so that a
/// stroke or an outline around it is never touched.
const FARTHEST_MM: f64 = 2.0 * flatcraft_core::transform::MAX_PLACEMENT_MM;

/// Whether a point has a place: it is a number, and not too far away.
fn has_place(p: Point) -> bool {
    p.x.abs() <= FARTHEST_MM && p.y.abs() <= FARTHEST_MM
}

/// How many points of the placed `path` have no place. An outline goes on without
/// one that is too far away ([`for_overlay`]), and a job with one that is no
/// number is refused.
pub(crate) fn without_place(path: &BezPath) -> usize {
    let of = |el: &PathEl| match *el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => vec![p],
        PathEl::QuadTo(a, b) => vec![a, b],
        PathEl::CurveTo(a, b, c) => vec![a, b, c],
        PathEl::ClosePath => Vec::new(),
    };
    let points = path.elements().iter().flat_map(of);
    points.filter(|p| !has_place(*p)).count()
}

/// `contours` without the points that the overlay code cannot take: one that is
/// no number would stop the program there. Everything goes through here first.
pub(crate) fn for_overlay(contours: &[Contour]) -> Cow<'_, [Contour]> {
    let good = |p: &[f64; 2]| has_place(Point::new(p[0], p[1]));
    if contours.iter().flatten().all(good) {
        return Cow::Borrowed(contours);
    }
    let rest = |c: &Contour| -> Contour { c.iter().copied().filter(|p| good(p)).collect() };
    let rest = contours.iter().map(rest);
    Cow::Owned(rest.filter(|c: &Contour| c.len() > 1).collect())
}

/// `subj` (and `clip`, if any) united, each under `rule`. The result's
/// contours are oriented (outer edges one way, holes the other), so a
/// second boolean may read them with the non-zero rule.
fn boolean(
    subj: &[Contour],
    clip: &[Contour],
    rule: OverlayFill,
    tolerance: f64,
) -> Vec<Vec<Contour>> {
    let (subj, clip) = (for_overlay(subj), for_overlay(clip));
    if subj.is_empty() && clip.is_empty() {
        return Vec::new();
    }
    let mut options = OverlayOptions::<f64>::default();
    // Drops slivers that no knife can cut.
    options.min_output_area = tolerance * tolerance;
    let overlay_rule = if clip.is_empty() {
        OverlayRule::Subject
    } else {
        OverlayRule::Union
    };
    let (subj, clip) = (subj.into_owned(), clip.into_owned());
    FloatOverlay::with_subj_and_clip_custom(&subj, &clip, options, Solver::default())
        .overlay(overlay_rule, rule)
}

fn is_finite(path: &BezPath) -> bool {
    path.elements().iter().all(|el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => p.is_finite(),
        PathEl::QuadTo(a, b) => a.is_finite() && b.is_finite(),
        PathEl::CurveTo(a, b, c) => a.is_finite() && b.is_finite() && c.is_finite(),
        PathEl::ClosePath => true,
    })
}

/// `path` with every subpath whose ends meet within `CLOSE_TOLERANCE_MM`
/// closed, its last point moved onto its start, so the stroker joins the
/// ends instead of capping them.
fn close_meeting_ends(path: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    for mut sub in subpaths(path.iter()) {
        let start = sub.start;
        if !sub.closed
            && let Some(last) = sub.segments.last_mut()
            && let Some(end) = last.end_point()
            && end.distance(start) < CLOSE_TOLERANCE_MM
        {
            *last = match *last {
                PathEl::LineTo(_) => PathEl::LineTo(start),
                PathEl::QuadTo(a, _) => PathEl::QuadTo(a, start),
                PathEl::CurveTo(a, b, _) => PathEl::CurveTo(a, b, start),
                other => other,
            };
            sub.closed = true;
        }
        out.extend(sub.elements());
    }
    out
}

/// Flattened closed contours of a path; open subpaths are closed
/// implicitly, as a fill does.
fn contours(path: impl IntoIterator<Item = PathEl>, tolerance: f64) -> Vec<Contour> {
    subpaths(path)
        .iter()
        .filter_map(|sub| sub.contour(tolerance))
        .collect()
}

fn ring(c: &[[f64; 2]]) -> BezPath {
    let mut p = BezPath::new();
    p.move_to(Point::new(c[0][0], c[0][1]));
    for q in &c[1..] {
        p.line_to(Point::new(q[0], q[1]));
    }
    p.close_path();
    p
}

#[cfg(test)]
pub(crate) mod tests {
    thread_local! {
        /// How often `cut_bounds` ran on this thread.
        pub(crate) static CUT_BOUNDS_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// How often an object was cut (not taken over) on this thread.
        pub(crate) static OBJECT_CUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// How often the neck search opened a shape on this thread.
        pub(crate) static NECK_OPENINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// How often a skeleton was built on this thread.
        pub(crate) static SKELETONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    use super::*;
    use kurbo::ParamCurveArclen as _;

    /// A square of 10 mm, and one with a point that is no number, one too far
    /// away and one with nothing else.
    pub(crate) fn with_bad_points() -> Vec<Contour> {
        let square = |x: f64| vec![[x, 0.0], [x + 10.0, 0.0], [x + 10.0, 10.0], [x, 10.0]];
        let mut all = vec![square(0.0), square(20.0), square(40.0)];
        all[1].insert(2, [f64::NAN, 5.0]);
        all[2].insert(0, [5.0, f64::INFINITY]);
        all[2].push([-1e200, 0.0]);
        all.push(vec![[f64::NAN; 2]; 3]);
        all
    }

    #[test]
    fn a_point_that_is_no_number_stops_nothing() {
        let bad = with_bad_points();
        let good = for_overlay(&bad);
        assert_eq!(good.len(), 3);
        assert!(good.iter().all(|c| c.len() == 4), "{good:?}");
        assert!(matches!(for_overlay(&good), Cow::Borrowed(_)));
        assert_eq!(boolean(&bad, &[], OverlayFill::NonZero, 0.01).len(), 3);
        assert_eq!(boolean(&bad, &bad, OverlayFill::NonZero, 0.01).len(), 3);
        assert!(boolean(&bad[3..], &[], OverlayFill::NonZero, 0.01).is_empty());
        assert!(shape_without(&bad, &bad, 0.01).is_empty());
        for shape in bad.chunks(1).chain([&bad[..]]) {
            for precheck in [false, true] {
                necks_of(shape, 1.0, 0.01, precheck);
            }
            spurs(&bad, &[shape.to_vec()], 0.01);
        }
    }

    /// No design reaches farther than the size limit, and an edge that is as
    /// long as the workshop takes no more marks than a few millions.
    #[test]
    fn a_far_point_and_a_long_edge_stay_cheap() {
        let far = |x: f64| vec![vec![[0.0, 0.0], [x, 0.0], [10.0, 10.0], [0.0, 10.0]]];
        assert_eq!(for_overlay(&far(1e6))[0].len(), 4);
        assert_eq!(for_overlay(&far(1e7))[0].len(), 3);
        let edge = [[0.0, 0.0], [60_000.0, 0.0]];
        let lines = [&edge[..]];
        let index = NearIndex::new(&lines, 0.01);
        let marks = index.grid.len();
        assert!(marks <= 2_100_000, "{marks}");
        for x in [0.0, 0.013, 1234.5678, 59_999.99] {
            for (y, near) in [
                (0.0, true),
                (0.0099, true),
                (-0.0099, true),
                (0.0101, false),
            ] {
                assert_eq!(index.near([x, y]), near, "{x} {y}");
            }
        }
        assert!(!index.near([60_000.02, 0.0]) && !index.near([-0.02, 0.0]));
    }

    /// The path of [`spine_checked`].
    fn spine(ring: &[[f64; 2]], reach: f64) -> Option<BezPath> {
        spine_checked(ring, reach).map(|(path, _)| path)
    }

    #[test]
    fn a_path_without_segments_has_no_cut_bounds() {
        for stray in ["M50 50", "M50 50 Z"] {
            let path = CutPath {
                path: BezPath::from_svg(stray).unwrap(),
                color: None,
                label: None,
                paint: Default::default(),
            };
            for mode in [CutMode::AllLines, CutMode::ObjectOutlines] {
                let options = CutOptions {
                    mode,
                    ..CutOptions::default()
                };
                assert_eq!(
                    shape_bounds(&path, &options, Affine::IDENTITY),
                    None,
                    "{stray}"
                );
            }
        }
    }

    /// A tiny ring (its reach is a quarter of the ring) with a run of
    /// 60000 copies of one vertex: every vertex in the run used to walk
    /// the whole run, about 7e9 steps. There is no step counter, so the
    /// limit is generous: it only catches that blow-up, not timing noise.
    #[test]
    #[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --lib hairline_ends_of_a_tiny_ring -- --ignored"]
    fn hairline_ends_of_a_tiny_ring_with_many_duplicates_are_quick() {
        let mut ring = vec![[0.0, 0.0]];
        ring.extend(std::iter::repeat_n([0.3, 0.0], 60_000));
        ring.extend([[0.6, 0.0], [0.6, 0.02], [0.0, 0.02]]);
        let start = std::time::Instant::now();
        let _ = hairline_ends(&ring, HAIRLINE_MM);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn meeting_ends_are_closed() {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((10.0, 0.0));
        p.line_to((10.0, 10.0));
        p.line_to((0.005, 0.0));
        let c = close_meeting_ends(&p);
        assert_eq!(c.elements().last(), Some(&PathEl::ClosePath));
        assert_eq!(c.elements()[3], PathEl::LineTo(Point::new(0.0, 0.0)));
        let mut open = BezPath::new();
        open.move_to((0.0, 0.0));
        open.line_to((10.0, 0.0));
        assert_eq!(close_meeting_ends(&open), open);
    }

    #[test]
    fn drawing_after_a_close_starts_at_the_closed_start() {
        let mut p = BezPath::new();
        p.move_to((1.0, 2.0));
        p.line_to((10.0, 2.0));
        p.close_path();
        p.line_to((1.0, 9.0));
        p.move_to((5.0, 5.0));
        let subs = subpaths(p.iter());
        assert_eq!(subs.len(), 2, "a move alone is no subpath");
        assert!(subs[0].closed && !subs[1].closed);
        assert_eq!(subs[1].start, Point::new(1.0, 2.0));
        assert_eq!(subs[1].segments, vec![PathEl::LineTo(Point::new(1.0, 9.0))]);
    }

    #[test]
    fn spine_of_a_there_and_back_line_is_the_line() {
        let s = spine(&[[0.0, 0.0], [50.0, 0.0], [0.0, 0.0]], HAIRLINE_MM).unwrap();
        let line = [
            PathEl::MoveTo(Point::new(0.0, 0.0)),
            PathEl::LineTo(Point::new(50.0, 0.0)),
        ];
        assert_eq!(s.elements(), line.as_slice());
        assert!(spine(&[[1.0, 1.0], [1.0, 1.0]], HAIRLINE_MM).is_none());
    }

    #[test]
    fn spine_of_a_thin_rectangle_runs_through_its_middle() {
        let s = spine(
            &[[0.0, 0.0], [50.0, 0.0], [50.0, 0.08], [0.0, 0.08]],
            HAIRLINE_MM,
        )
        .unwrap();
        let pts: Vec<Point> = s.elements().iter().filter_map(|e| e.end_point()).collect();
        assert_eq!(pts.len(), 4, "{pts:?}");
        // From a corner to a corner, with the long run on the middle.
        assert!(pts[1].distance(Point::new(0.04, 0.04)) < 1e-3, "{pts:?}");
        assert!(pts[2].distance(Point::new(49.96, 0.04)) < 1e-3, "{pts:?}");
    }

    #[test]
    fn all_near_finds_far_points_along_long_segments() {
        let line = [[0.0, 0.0], [30.0, 40.0], [30.0, 40.1]];
        // On the long diagonal, off it by 0.15 and by 0.25.
        assert!(all_near([[15.0, 20.0], [15.12, 19.91]], &line, 0.2));
        assert!(!all_near([[15.0, 20.0], [15.2, 19.85]], &line, 0.2));
        assert!(!all_near([[30.0, 40.4]], &line, 0.2));
        assert!(all_near(std::iter::empty(), &line, 0.2));
    }

    #[test]
    fn a_side_that_misses_a_long_ring_edge_is_not_cut_alone() {
        // Two ends, one side over an apex 5 mm up, the other side one
        // straight 50 mm edge. The longer side passes through all three
        // vertices, but the straight edge is up to 5 mm away from it.
        let ring = [[0.0, 0.0], [25.0, 5.0], [50.0, 0.0]];
        assert_eq!(hairline_ends(&ring, HAIRLINE_MM), Some((0, 2)));
        assert!(
            spine(&ring, HAIRLINE_MM).is_none(),
            "{:?}",
            spine(&ring, HAIRLINE_MM)
        );
    }

    /// The samples are streamed, never collected: a 1000 km edge costs
    /// nothing until its samples are asked for.
    #[test]
    fn ring_samples_are_streamed() {
        let ring = [[0.0, 0.0], [1e9, 0.0], [1e9, 0.05]];
        let first: Vec<[f64; 2]> = ring_samples(&ring, HAIRLINE_MM).take(3).collect();
        assert_eq!(first[0], [0.0, 0.0]);
        assert!((first[1][0] - HAIRLINE_MM).abs() < 1e-6, "{first:?}");
    }

    #[test]
    fn ring_samples_are_at_most_a_hairline_apart() {
        let ring = [[0.0, 0.0], [50.0, 0.0], [50.0, 0.05], [10.0, 0.25]];
        let samples: Vec<[f64; 2]> = ring_samples(&ring, HAIRLINE_MM).collect();
        assert!(ring.iter().all(|v| samples.contains(v)));
        let n = samples.len();
        for k in 0..n {
            let (a, b) = (samples[k], samples[(k + 1) % n]);
            let d = (b[0] - a[0]).hypot(b[1] - a[1]);
            assert!(d <= HAIRLINE_MM + 1e-12, "{a:?} {b:?}");
        }
        // About one sample per 0.1 mm of ring, not more.
        assert!(n < 1100, "{n}");
    }

    #[test]
    fn a_loop_without_tips_has_no_ends() {
        let circle: Vec<[f64; 2]> = (0..48)
            .map(|k| {
                let a = f64::from(k) * std::f64::consts::TAU / 48.0;
                [0.05 * a.cos(), 0.05 * a.sin()]
            })
            .collect();
        assert_eq!(hairline_ends(&circle, HAIRLINE_MM), None);
        assert!(spine(&circle, HAIRLINE_MM).is_none());
    }

    #[test]
    fn sides_that_do_not_run_alike_give_one_side() {
        // Out along a straight line, back with a small zigzag near one
        // end. The zigzag makes that side longer, so points at the same
        // share of the two sides drift more than 1 mm apart and the
        // middle is not trusted. The zigzag side still runs within
        // 0.2 mm of the whole ring, so it is cut alone.
        let mut ring = vec![[0.0, 0.0], [50.0, 0.0]];
        for k in 0..=20 {
            let y = if k % 2 == 0 { 0.02 } else { 0.17 };
            ring.push([10.0 - 0.1 * f64::from(k), y]);
        }
        let s = spine(&ring, HAIRLINE_MM).unwrap();
        let pts: Vec<Point> = s.elements().iter().filter_map(|e| e.end_point()).collect();
        let mut side: Vec<Point> = ring[1..].iter().map(|p| Point::new(p[0], p[1])).collect();
        side.push(Point::new(0.0, 0.0));
        side.reverse();
        assert_eq!(pts, side);
    }

    #[test]
    fn a_side_with_a_detour_does_not_stand_for_the_ring() {
        // Back with a 3 mm detour: the longer side leaves the straight
        // side uncut under the detour, so neither is cut alone.
        let ring = [
            [0.0, 0.0],
            [50.0, 0.0],
            [30.0, 0.02],
            [25.0, 3.0],
            [20.0, 0.02],
        ];
        assert!(
            spine(&ring, HAIRLINE_MM).is_none(),
            "{:?}",
            spine(&ring, HAIRLINE_MM)
        );
    }

    /// Pins the clip rules: a line on the fill's edge gives nothing, a
    /// line across it gives its part inside and its parts outside.
    #[test]
    fn spurs_keep_both_sides_and_leave_the_edge() {
        let square = vec![vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]];
        let on_edge = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]];
        assert!(spurs(&[on_edge], std::slice::from_ref(&square), 0.01).is_empty());
        // Along the edge, then away from it: only the part away is cut.
        let edge_then_tail = vec![[0.0, 10.0], [0.0, 0.0], [-5.0, -5.0]];
        let parts = spurs(&[edge_then_tail], std::slice::from_ref(&square), 0.01);
        assert_eq!(parts.len(), 1, "{parts:?}");
        let length: f64 = parts[0].segments().map(|s| s.arclen(1e-9)).sum();
        assert!((length - 50f64.sqrt()).abs() < 1e-6, "{parts:?}");
        // Across: the two parts outside are cut; the chord inside runs
        // from edge to edge, so it is hidden under the fill.
        let across = vec![[-5.0, 5.0], [15.0, 5.0]];
        let parts = spurs(&[across], std::slice::from_ref(&square), 0.01);
        let lengths: Vec<f64> = parts
            .iter()
            .map(|p| p.segments().map(|s| s.arclen(1e-9)).sum::<f64>())
            .collect();
        assert_eq!(lengths.len(), 2, "{parts:?}");
        assert!(
            lengths.iter().all(|l| (l - 5.0).abs() < 1e-6),
            "{lengths:?}"
        );
        // A tail into the fill has a free end inside: it is cut.
        let tail = vec![[0.0, 0.0], [4.0, 4.0]];
        let parts = spurs(&[tail], std::slice::from_ref(&square), 0.01);
        assert_eq!(parts.len(), 1, "{parts:?}");
        // A loop inside is a hidden edge.
        let inner = vec![[2.0, 2.0], [8.0, 2.0], [8.0, 8.0], [2.0, 8.0], [2.0, 2.0]];
        assert!(spurs(&[inner], &[square], 0.01).is_empty());
    }

    #[test]
    fn chain_once_cuts_a_there_and_back_line_once() {
        let out = chain_once(&[
            vec![[0.0, 0.0], [5.0, 5.0], [0.0, 0.0]],
            vec![[5.0, 5.0], [9.0, 5.0]],
        ]);
        assert_eq!(out.len(), 1, "{out:?}");
        assert_eq!(out[0].len(), 3, "{out:?}");
    }

    /// The box memo stays within its size, and never keeps geometry alive.
    #[test]
    fn the_box_memo_is_bounded_and_holds_no_geometry() {
        // A memo of its own: other tests use the process-wide one meanwhile.
        let memo = std::sync::Mutex::new(BoundsMemo::default());
        let len = || memo.lock().unwrap().0.len();
        let mut objects = Vec::new();
        let mut k = 0;
        // Past the first time it is full, until it is full again.
        while k < BOUNDS_MEMO_SIZE + 60 || len() < BOUNDS_MEMO_SIZE {
            k += 1;
            let x = k as f64;
            let path = kurbo::Rect::new(x, 0.0, x + 5.0, 5.0).to_path(0.01);
            let geometry = vec![CutPath {
                path: path.clone(),
                color: None,
                label: None,
                paint: Default::default(),
            }];
            let o = Object::shape_only(
                Arc::new(geometry),
                path.bounding_box(),
                Default::default(),
                CutOptions::default(),
            );
            let _ = cut_bounds_in(&memo, &o, Knife::default());
            assert_eq!(Arc::strong_count(&o.geometry), 1, "held only weakly");
            assert!(len() <= BOUNDS_MEMO_SIZE, "{}", len());
            objects.push(o);
        }
        assert_eq!(len(), BOUNDS_MEMO_SIZE);
        // A second ask of a recent box is served from the memo.
        let last = objects.last().unwrap();
        assert_eq!(
            cut_bounds_in(&memo, last, Knife::default()),
            cut_bounds_in(&memo, last, Knife::default())
        );
        // Closed documents leave dead boxes; the next one clears them.
        objects.clear();
        let path = kurbo::Rect::new(0.0, 0.0, 1.0, 1.0).to_path(0.01);
        let o = Object::shape_only(
            Arc::new(vec![CutPath {
                path: path.clone(),
                color: None,
                label: None,
                paint: Default::default(),
            }]),
            path.bounding_box(),
            Default::default(),
            CutOptions::default(),
        );
        let _ = cut_bounds_in(&memo, &o, Knife::default());
        assert_eq!(len(), 1);
    }

    #[test]
    fn mean_width_of_a_strip_is_its_width() {
        let strip = vec![vec![[0.0, 0.0], [50.0, 0.0], [50.0, 0.1], [0.0, 0.1]]];
        assert!((mean_width(&[strip]) - 0.1).abs() < 1e-3);
        assert_eq!(mean_width(&[]), 0.0);
    }

    #[test]
    fn stroke_widths_follow_the_knife_they_are_asked_for() {
        // A 2 mm stroke with the default options (Auto follows the blade):
        // outlined by a 0.25 mm blade (1.5 mm), cut once by 0.45 (2.7 mm).
        let paint = Paint {
            fill: None,
            stroke: Some(flatcraft_core::geometry::StrokeInfo {
                width_mm: 2.0,
                join: Join::Round,
                cap: Cap::Round,
            }),
        };
        let options = CutOptions::default();
        let id = Affine::IDENTITY;
        assert_eq!(auto_centre_line_width(paint, &options, id, 0.125), None);
        assert_eq!(outline_width(paint, &options, id, 0.125), Some(2.0));
        assert_eq!(
            auto_centre_line_width(paint, &options, id, 0.225),
            Some(2.0)
        );
        assert_eq!(outline_width(paint, &options, id, 0.225), None);
    }

    #[test]
    fn convex_shapes_are_told_apart_from_others() {
        let square = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [5.0, 10.0],
            [0.0, 10.0],
        ];
        assert!(is_convex(&square));
        let ell = [
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 5.0],
            [5.0, 5.0],
            [5.0, 10.0],
            [0.0, 10.0],
        ];
        assert!(!is_convex(&ell));
        // A convex shape never has a neck: the opening is not even tried.
        assert_eq!(split_necks(&[square.to_vec()], 0.125, 0.01), None);
    }

    #[test]
    fn a_shape_without_thin_parts_skips_the_skeleton() {
        // Shapes that are not convex but have no thin part: an "L", a "U"
        // with 2 mm stems, and the union of overlapping discs (shallow
        // notches between them). None pays the opening of the neck
        // search or builds a skeleton.
        let ell = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 5.0],
            [5.0, 5.0],
            [5.0, 10.0],
            [0.0, 10.0],
        ];
        let u = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [10.0, 10.0],
            [8.0, 10.0],
            [8.0, 2.0],
            [2.0, 2.0],
            [2.0, 10.0],
            [0.0, 10.0],
        ];
        let discs: Vec<Contour> = (0..5)
            .flat_map(|k| {
                contours(
                    kurbo::Circle::new((f64::from(k) * 0.4, 0.0), 6.0).path_elements(1e-3),
                    1e-3,
                )
            })
            .collect();
        let union = boolean(&discs, &[], OverlayFill::NonZero, 0.01).swap_remove(0);
        assert!(!is_convex(&union[0]));
        for shape in [vec![ell], vec![u], union] {
            NECK_OPENINGS.set(0);
            SKELETONS.set(0);
            assert_eq!(split_necks(&shape, 0.125, 0.01), None);
            let mut path = BezPath::new();
            for c in &shape {
                path.extend(ring(c));
            }
            let (out, left) = fill_edges(&path, OverlayFill::NonZero, Some(0.2), 0.01, 0.125);
            assert_eq!((out.len(), left.slivers), (shape.len(), 0));
            assert_eq!(NECK_OPENINGS.get(), 0, "{shape:?}");
            assert_eq!(SKELETONS.get(), 0);
        }
        // A thin bar pays the opening; a branched hairline builds a
        // skeleton.
        NECK_OPENINGS.set(0);
        let bell = vec![
            [10.0, 10.0],
            [20.0, 10.0],
            [20.0, 14.97],
            [40.0, 14.97],
            [40.0, 10.0],
            [50.0, 10.0],
            [50.0, 20.0],
            [40.0, 20.0],
            [40.0, 15.03],
            [20.0, 15.03],
            [20.0, 20.0],
            [10.0, 20.0],
        ];
        assert!(split_necks(&[bell], 0.125, 0.01).is_some());
        assert_eq!(NECK_OPENINGS.get(), 1);
        SKELETONS.set(0);
        let h = 0.03;
        let tee = vec![
            [40.0, 50.0 - h],
            [60.0, 50.0 - h],
            [60.0, 50.0 + h],
            [50.0 + h, 50.0 + h],
            [50.0 + h, 60.0],
            [50.0 - h, 60.0],
            [50.0 - h, 50.0 + h],
            [40.0, 50.0 + h],
        ];
        fill_edges(&ring(&tee), OverlayFill::NonZero, Some(0.2), 0.01, 0.125);
        assert_eq!(SKELETONS.get(), 1);
    }

    /// A square of side `s` at (`x`, `y`).
    fn sq(x: f64, y: f64, s: f64) -> Contour {
        vec![[x, y], [x + s, y], [x + s, y + s], [x, y + s]]
    }

    /// A bar `w` wide from `a` to `b`.
    fn bar(a: [f64; 2], b: [f64; 2], w: f64) -> Contour {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        let (nx, ny) = (-dy / len * w / 2.0, dx / len * w / 2.0);
        vec![
            [a[0] + nx, a[1] + ny],
            [a[0] - nx, a[1] - ny],
            [b[0] - nx, b[1] - ny],
            [b[0] + nx, b[1] + ny],
        ]
    }

    fn turned(c: Contour, deg: f64) -> Contour {
        let (s, k) = deg.to_radians().sin_cos();
        c.into_iter()
            .map(|p| [p[0] * k - p[1] * s, p[0] * s + p[1] * k])
            .collect()
    }

    /// The pre-check never changes what the opening finds, for every
    /// shape of the fill boolean of `parts` (read with `rule`).
    fn same_necks(parts: &[Contour], rule: OverlayFill, min_width: f64) {
        for shape in boolean(parts, &[], rule, 0.01) {
            let with = necks_of(&shape, min_width, 0.01, true);
            let without = necks_of(&shape, min_width, 0.01, false);
            assert_eq!(with, without, "{shape:?}");
        }
    }

    /// The seed of every property run in CI, as `CI_SEED` in
    /// flatcraft-path's `tests/support/shapes.rs`: CI draws the same cases on
    /// every run and every OS, so a red run is real and repeats. A failure
    /// still writes its `cc` line to the `proptest-regressions` file, which
    /// replays first.
    const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

    /// The proptest settings of a CI property run of `cases` cases.
    fn ci_config(cases: u32) -> proptest::test_runner::Config {
        proptest::test_runner::Config {
            cases,
            rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
            ..proptest::test_runner::Config::default()
        }
    }

    proptest::proptest! {
        #![proptest_config(ci_config(48))]

        #[test]
        fn the_thin_part_test_never_changes_the_necks(
            s1 in 1.0f64..10.0,
            s2 in 1.0f64..10.0,
            w in 0.005f64..0.4,
            len in 0.02f64..8.0,
            deg in 0.0f64..360.0,
            frame in 0.01f64..0.4,
            arm in 0.5f64..6.0,
            blade in 0.15f64..0.6,
        ) {
            let min_width = blade / 2.0;
            // A dumbbell: two squares and a bar between them.
            let y = s1 / 2.0;
            let dumbbell = [
                sq(0.0, 0.0, s1),
                bar([s1 - 0.01, y], [s1 + len + 0.01, y], w),
                sq(s1 + len, y - s2 / 2.0, s2),
            ];
            same_necks(&dumbbell.map(|c| turned(c, deg)), OverlayFill::NonZero, min_width);
            // A frame thin on one side: an even-odd hole.
            let hole = vec![
                [3.0, 3.0],
                [20.0 - frame, 3.0],
                [20.0 - frame, 17.0],
                [3.0, 17.0],
            ];
            same_necks(&[turned(sq(0.0, 0.0, 20.0), deg), turned(hole, deg)], OverlayFill::EvenOdd, min_width);
            // Three squares joined by a "T" of bars, and a thin star with
            // a free arm.
            let c = [20.0, 20.0];
            let ends = [[20.0 - 8.0 - arm, 20.0], [20.0 + 8.0 + arm, 20.0], [20.0, 20.0 + 8.0 + arm]];
            let mut tee: Vec<Contour> = ends.iter().map(|e| bar(c, *e, w)).collect();
            tee.push(sq(ends[0][0] - s1, 20.0 - s1 / 2.0, s1));
            tee.push(sq(ends[1][0], 20.0 - s2 / 2.0, s2));
            tee.push(sq(20.0 - s1 / 2.0, ends[2][1], s1));
            same_necks(&tee.iter().map(|c| turned(c.clone(), deg)).collect::<Vec<_>>(), OverlayFill::NonZero, min_width);
            let star: Vec<Contour> = (0..5)
                .map(|k| {
                    let a = (deg + 72.0 * f64::from(k)).to_radians();
                    bar(c, [c[0] + (arm + 1.0) * a.cos(), c[1] + (arm + 1.0) * a.sin()], w)
                })
                .chain([sq(c[0] + arm, c[1] - s1 / 2.0, s1)])
                .collect();
            same_necks(&star, OverlayFill::NonZero, min_width);
        }
    }

    #[test]
    fn open_subpaths_close_for_fills() {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((10.0, 0.0));
        p.line_to((10.0, 10.0));
        assert_eq!(contours(p.iter(), 0.01).len(), 1);
    }
}
