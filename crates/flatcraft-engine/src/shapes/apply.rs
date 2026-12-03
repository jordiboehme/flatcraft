//! Applying shape edits to the base geometry: every ring is placed by the
//! edits of the rings that hold it (outermost first), then its own edit,
//! and hidden with any of them.

use flatcraft_core::geometry::CutPath;
use flatcraft_core::shapes::{ShapeEdit, ShapeIndex, ShapeRef, is_identity};
use kurbo::{Affine, BezPath};

use super::index::subpaths;

/// The edit of `ring`: the one whose key equals the ring's key exactly.
pub fn edit_of<'a>(
    index: &ShapeIndex,
    edits: &'a [ShapeEdit],
    ring: usize,
) -> Option<&'a ShapeEdit> {
    let key = &index.rings[ring].key;
    edits.iter().find(|e| e.ring == *key)
}

/// Where `ring` is placed: the edits of its holders, outermost first, times
/// its own edit. A hole moves with its shape, an island with its hole and
/// that hole's shape. Identity where none of them is edited.
pub fn placed_affine(index: &ShapeIndex, edits: &[ShapeEdit], ring: usize) -> Affine {
    index
        .holders(ring)
        .into_iter()
        .chain([ring])
        .filter_map(|r| edit_of(index, edits, r))
        .fold(Affine::IDENTITY, |placed, e| placed * e.affine())
}

/// True if `ring` or one of the rings that hold it is hidden: a hidden
/// shape hides its holes and islands, a hidden hole is filled and hides the
/// islands in it.
pub fn is_hidden(index: &ShapeIndex, edits: &[ShapeEdit], ring: usize) -> bool {
    index
        .holders(ring)
        .into_iter()
        .chain([ring])
        .any(|r| edit_of(index, edits, r).is_some_and(|e| e.hidden))
}

/// The base geometry with its edits applied.
#[derive(Debug, Clone, Default)]
pub struct Applied {
    /// The shown rings, placed, per base path; a path with no shown ring
    /// is left out.
    pub paths: Vec<CutPath>,
    /// `ring_map[p][s]` is the base ring of subpath `s` of `paths[p]`.
    pub ring_map: Vec<Vec<usize>>,
    /// One path per hidden ring, placed, in base order.
    pub hidden: Vec<CutPath>,
    /// The shapes whose lines cross after the edits.
    pub crossing: Vec<ShapeRef>,
}

/// Applies `edits` to `base`, whose rings `index` holds. Each written path
/// is its base path's shown subpaths with their real curves placed; colour,
/// label and paint are kept. A path whose rings are all shown and in place
/// is written as it was.
pub fn apply(base: &[CutPath], index: &ShapeIndex, edits: &[ShapeEdit]) -> Applied {
    let mut ring_at: Vec<Vec<Option<usize>>> = vec![Vec::new(); base.len()];
    for (i, r) in index.rings.iter().enumerate() {
        let subs = &mut ring_at[r.path];
        if subs.len() <= r.sub {
            subs.resize(r.sub + 1, None);
        }
        subs[r.sub] = Some(i);
    }

    let mut out = Applied::default();
    for (p, cut) in base.iter().enumerate() {
        // Per subpath: its ring, where it is placed and whether it is hidden.
        let placed: Vec<Option<(usize, Affine, bool)>> = ring_at[p]
            .iter()
            .map(|r| {
                r.map(|r| {
                    let affine = placed_affine(index, edits, r);
                    (r, affine, is_hidden(index, edits, r))
                })
            })
            .collect();
        if placed
            .iter()
            .flatten()
            .all(|(_, a, h)| !h && *a == Affine::IDENTITY)
        {
            out.paths.push(cut.clone());
            out.ring_map
                .push(placed.iter().flatten().map(|(r, ..)| *r).collect());
            continue;
        }

        let with_path = |path| CutPath {
            path,
            color: cut.color,
            label: cut.label.clone(),
            paint: cut.paint,
        };
        let mut path = BezPath::new();
        let mut map = Vec::new();
        for ((part, _), at) in subpaths(&cut.path).into_iter().zip(&placed) {
            let Some((r, affine, hidden)) = *at else {
                continue;
            };
            let part = affine * part;
            if hidden {
                out.hidden.push(with_path(part));
            } else {
                path.extend(part);
                map.push(r);
            }
        }
        if !map.is_empty() {
            out.paths.push(with_path(path));
            out.ring_map.push(map);
        }
    }
    out
}

/// `edits` without the shown ones that change nothing.
pub fn identity_free(mut edits: Vec<ShapeEdit>) -> Vec<ShapeEdit> {
    edits.retain(|e| e.hidden || !is_identity(&e.affine));
    edits
}
