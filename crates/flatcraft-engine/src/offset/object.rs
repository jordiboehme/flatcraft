//! The outline object: its geometry, placement, cut options and source
//! made from an [`Outline`] and the sources it was built from.
//!
//! A linked outline is built at identity: its geometry is in mat mm and
//! its transform only puts its centre where its box is, so the placed
//! outline is the computed one. When it becomes a plain object, [`rebase`]
//! moves its local mm to the origin of its cache SVG, as an import of
//! those bytes gives them.

use std::sync::Arc;

use flatcraft_core::document::{CutMode, Object, Source, StrokeMode};
use flatcraft_core::offset::{Basis, Built, Facts, SourceAt};
use flatcraft_core::transform::Transform;
use kurbo::{Affine, Rect};

use super::{Outline, Params, SOURCE_NAME, cache_svg, input_of, outline, paths_of};

/// Makes `o` the outline `outline` of `sources`: its geometry, box, frame,
/// placement at identity, cut options, source and the Basis it was built
/// from. An empty outline keeps the transform it had, so the object stays
/// where it was. The overcut is the person's and stays.
pub fn apply(o: &mut Object, outline: &Outline, sources: &[&Object]) {
    let bounds = outline.bounds().unwrap_or(Rect::ZERO);
    o.geometry = Arc::new(paths_of(outline));
    o.local_bounds = bounds;
    o.frame = bounds;
    if !outline.is_empty() {
        o.transform = Transform {
            center_mm: bounds.center(),
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
            mirror: false,
        };
    }
    o.cut.mode = CutMode::ObjectOutlines;
    o.cut.strokes = StrokeMode::Auto;
    o.cut.auto_threshold_mm = None;
    o.link_group = None;
    o.source = Source::Svg {
        name: SOURCE_NAME.to_string(),
        bytes: Arc::from(cache_svg(outline).into_bytes()),
    };
    let built = Built {
        sources: sources
            .iter()
            .map(|s| SourceAt {
                id: s.id,
                placement: s.transform.affine(s.local_bounds),
                geometry: s.geometry.clone(),
                cut: s.cut,
            })
            .collect(),
        facts: Facts {
            vanished: outline.is_empty(),
            parts_lost: outline.parts_lost,
        },
        transform: o.transform,
    };
    if let Some(offset) = o.offset.as_mut() {
        offset.basis = Basis(Some(built));
    }
}

/// Builds the outline object `o` from `sources` with its own settings,
/// through the shared cache. Calling it on an object that is not an
/// outline is an internal error: a debug build stops on it, a release
/// build leaves the object as it is.
pub fn build(o: &mut Object, sources: &[&Object]) {
    let Some(offset) = o.offset.as_ref() else {
        debug_assert!(false, "object {} is not an outline", o.id.0);
        return;
    };
    let made = outline(&input_of(sources, Params::of(offset)));
    apply(o, &made, sources);
}

/// Moves the local mm of an outline that becomes a plain object to the
/// origin of its frame: its geometry, `local_bounds` and `frame` shift
/// together by minus the frame's origin, and the transform stays. The
/// transform places the centre of `local_bounds`, so every placed point
/// stays where it was. Afterwards the geometry, box and frame are what an
/// import of the cache SVG gives (its viewBox starts at the frame's
/// origin), and so is its colour ([`take_black`]). An object whose frame
/// already starts at the origin only takes the colour.
pub fn rebase(o: &mut Object) {
    take_black(o);
    let by = -o.frame.origin().to_vec2();
    if by == kurbo::Vec2::ZERO {
        return;
    }
    let shift = Affine::translate(by);
    o.geometry = Arc::new(
        o.geometry
            .iter()
            .map(|p| {
                let mut p = p.clone();
                p.path.apply_affine(shift);
                p
            })
            .collect(),
    );
    o.local_bounds = o.local_bounds + by;
    o.frame = o.frame + by;
}

/// Gives the paths of `o` without a colour the black their own SVG draws
/// them in, for an outline or a basic shape that becomes a plain object:
/// made from its settings it has no colour, and an open would give
/// it this one.
pub(crate) fn take_black(o: &mut Object) {
    if o.geometry.iter().all(|p| p.color.is_some()) {
        return;
    }
    for p in Arc::make_mut(&mut o.geometry) {
        p.color.get_or_insert([0, 0, 0]);
    }
}

/// The transform whose `affine(local)` is the rigid motion `d` (a turn, a
/// move and maybe a mirror, no scale).
pub fn transform_of(d: Affine, local: Rect) -> Transform {
    // kurbo: (x, y) -> (a x + c y + e, b x + d y + f), and
    // `Affine::rotate(t)` is [cos t, sin t, -sin t, cos t]. For
    // R(t) * diag(s, 1) with s = +-1: c = -sin t, d = cos t, and the
    // determinant is s.
    let [a, b, c, dd, _, _] = d.as_coeffs();
    Transform {
        center_mm: d * local.center(),
        scale_x: 1.0,
        scale_y: 1.0,
        rotation_deg: crate::commands::normalize_deg((-c).atan2(dd).to_degrees()),
        mirror: a * dd - b * c < 0.0,
    }
}
