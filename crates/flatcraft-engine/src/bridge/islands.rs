//! The parts of a cut that fall out: sheet islands and inner pieces.
//!
//! - **Sheet island:** a part of the kept sheet of a Stencil object that
//!   its cuts separate from the sheet, like the middle of an O.
//! - **Inner piece:** a kept piece of a Pieces object inside a hole of
//!   another of its pieces, like a dot inside a ring.
//!
//! Separate pieces (stickers, letters as pieces) are never islands, unless
//! [`find`] is asked to join them. Both readings work on the bridged cut,
//! so a bridged counter is no island any more:
//!
//! - [`count`]: the depth of each ring among the object's own rings, for
//!   the check.
//! - [`find`]: the kept components, for Auto bridges.

use std::collections::BTreeMap;

use flatcraft_core::document::{KeepMode, ObjectId};
use kurbo::{PathEl, Point, Rect};

use super::span::{self, Owner, TOUCH_MM, Waste, flat};
use crate::cutgeom::{Contour, CutGeometry, CutPiece};
use crate::job::JobInput;

/// How many parts of an object with `pieces` (its cut) fall out, by the
/// depth of each closed ring among its other rings:
///
/// - Stencil: the rings at odd depth (the counter of an O, inside the
///   letter's outline).
/// - Pieces: the rings at even depth of 2 or more (a dot inside a ring).
/// - Both: none.
///
/// Each ring is flattened within `tolerance` and tested by one of its
/// points against the rings whose box holds that point.
pub fn count(pieces: &[CutPiece], keep: KeepMode, tolerance: f64) -> usize {
    let falls = |depth: usize| match keep {
        KeepMode::Stencil => depth % 2 == 1,
        KeepMode::Pieces => depth >= 2 && depth.is_multiple_of(2),
        KeepMode::Both => false,
    };
    if keep == KeepMode::Both {
        return 0;
    }
    let rings = closed_rings(pieces, tolerance);
    (0..rings.len())
        .filter(|&i| {
            let q = rings[i].0[0];
            let depth = (0..rings.len())
                .filter(|&j| j != i && rings[j].1.contains(q))
                .filter(|&j| {
                    flatcraft_path::containment::point_in_ring(q, &rings[j].0) == Some(true)
                })
                .count();
            falls(depth)
        })
        .count()
}

/// The closed rings of `pieces`, flattened, with their boxes.
fn closed_rings(pieces: &[CutPiece], tolerance: f64) -> Vec<(Vec<Point>, Rect)> {
    let mut rings: Vec<(Vec<Point>, Rect)> = Vec::new();
    for cut in pieces.iter().map(|p| &p.path) {
        let mut ring: Vec<Point> = Vec::new();
        let mut finish = |ring: &mut Vec<Point>, closed: bool| {
            if closed && ring.len() > 2 {
                let b = ring
                    .iter()
                    .skip(1)
                    .fold(Rect::from_points(ring[0], ring[0]), |r, q| r.union_pt(*q));
                rings.push((std::mem::take(ring), b));
            } else {
                ring.clear();
            }
        };
        kurbo::flatten(cut, tolerance.max(0.01), |el| match el {
            PathEl::MoveTo(q) => {
                finish(&mut ring, false);
                ring.push(q);
            }
            PathEl::LineTo(q) => ring.push(q),
            PathEl::ClosePath => finish(&mut ring, true),
            _ => {}
        });
        finish(&mut ring, false);
    }
    rings
}

/// One part that falls out.
#[derive(Debug, Clone)]
pub struct Island {
    /// The object it belongs to: the Stencil object whose cuts free it
    /// from the sheet, or the Pieces object it is a piece of.
    pub object: ObjectId,
    /// Its kept area, read with the non-zero rule: the outer contour
    /// first, then its holes.
    pub area: Vec<Contour>,
    pub box_: Rect,
}

/// The kept components inside the objects `ids` that are not the main
/// component, in document order of their objects. The main component is
/// the sheet, or the largest piece when no object keeps the sheet. Read on
/// `geometry` (the cut of `input`, bridged) on any material.
///
/// - The sheet's components other than the one around everything, each
///   for the Stencil object it lies in.
/// - Pieces inside a hole of another piece of their object.
/// - With `join_pieces`, every other piece of a Pieces object too (every
///   cluster of touching or welded pieces, except the largest when no
///   object keeps the sheet).
pub fn find(
    input: &JobInput,
    geometry: &CutGeometry,
    ids: &[ObjectId],
    join_pieces: bool,
) -> Vec<Island> {
    let waste = Waste::of(&input.objects, geometry);
    let rank: BTreeMap<ObjectId, usize> = input
        .objects
        .iter()
        .enumerate()
        .map(|(k, o)| (o.id, k))
        .collect();
    let chosen = |id: ObjectId, keep: KeepMode| {
        ids.contains(&id)
            && waste
                .per_object
                .get(&id)
                .is_some_and(|w| w.counted && w.keep == keep)
    };
    let sheet = waste.sheet;
    let near = waste.near(sheet);
    let mut out: Vec<(usize, Island)> = Vec::new();
    let island = |object: ObjectId, shape: &span::Shape, b: Rect| {
        (
            rank.get(&object).copied().unwrap_or(usize::MAX),
            Island {
                object,
                area: shape.clone(),
                box_: b,
            },
        )
    };

    // Sheet islands: every part of the sheet that does not reach its edge.
    let at_edge = |b: Rect| {
        const EPS: f64 = 1e-6;
        b.x0 <= sheet.x0 + EPS
            || b.y0 <= sheet.y0 + EPS
            || b.x1 >= sheet.x1 - EPS
            || b.y1 >= sheet.y1 - EPS
    };
    for (shape, (owner, b)) in near.kept.iter().zip(&near.comps) {
        if *owner != Owner::Sheet || at_edge(*b) {
            continue;
        }
        let grown = span::grow(shape, TOUCH_MM);
        let holder = waste.per_object.iter().find_map(|(id, w)| {
            (chosen(*id, KeepMode::Stencil)
                && w.box_.contains(Point::new(b.x0, b.y0))
                && w.box_.contains(Point::new(b.x1, b.y1))
                && span::overlaps(&grown, &flat(&w.odd)))
            .then_some(*id)
        });
        if let Some(id) = holder {
            out.push(island(id, shape, *b));
        }
    }

    // Pieces: by object, the components it owns.
    let pieces: Vec<(ObjectId, &span::Shape, Rect)> = near
        .kept
        .iter()
        .zip(&near.comps)
        .filter_map(|(shape, (owner, b))| match owner {
            Owner::Piece(id)
                if waste.per_object.get(id).map(|w| w.keep) == Some(KeepMode::Pieces) =>
            {
                Some((*id, shape, *b))
            }
            _ => None,
        })
        .collect();
    let has_sheet = waste
        .per_object
        .values()
        .any(|w| w.counted && matches!(w.keep, KeepMode::Stencil | KeepMode::Both));
    let largest = if join_pieces && !has_sheet {
        pieces
            .iter()
            .enumerate()
            .filter(|(_, (id, _, _))| chosen(*id, KeepMode::Pieces))
            .map(|(k, (_, s, _))| (k, span::area(&flat(std::slice::from_ref(*s)))))
            .fold(None, |best: Option<(usize, f64)>, (k, a)| match best {
                Some((_, b)) if b >= a => best,
                _ => Some((k, a)),
            })
            .map(|(k, _)| k)
    } else {
        None
    };
    for (k, (id, shape, b)) in pieces.iter().enumerate() {
        if !chosen(*id, KeepMode::Pieces) || largest == Some(k) {
            continue;
        }
        let inner = || {
            let q = shape[0][0];
            let q = Point::new(q[0], q[1]);
            pieces.iter().enumerate().any(|(j, (other, s, ob))| {
                j != k
                    && other == id
                    && ob.contains(q)
                    && flatcraft_path::containment::point_in_ring(
                        q,
                        &s[0]
                            .iter()
                            .map(|p| Point::new(p[0], p[1]))
                            .collect::<Vec<_>>(),
                    ) == Some(true)
            })
        };
        if join_pieces || inner() {
            out.push(island(*id, shape, *b));
        }
    }
    out.sort_by_key(|(r, _)| *r);
    out.into_iter().map(|(_, i)| i).collect()
}
