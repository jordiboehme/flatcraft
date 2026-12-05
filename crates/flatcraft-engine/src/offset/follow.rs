//! The follow pass: after every command that changes a document, each
//! linked outline catches up with its sources.
//!
//! For each linked outline, in document order:
//!
//! - No listed source is left: it becomes a plain shape ([`rebase`]d, so
//!   it stays in place and matches its cache SVG), listed in
//!   [`Followed::detached`].
//! - Some listed sources are gone: the list keeps the rest and the outline
//!   is built again.
//! - Every source has the same geometry, cut options and id as at the last
//!   build, and each moved rigidly by the same motion `D`: the outline is
//!   carried, its transform set to `D` applied to the outline as built.
//!   Built at identity, this is absolute and never adds up, and it puts
//!   back any transform a command gave the outline itself. When no source
//!   moved since the build and the outline's transform is the one last
//!   written, nothing is written at all.
//! - Anything else, or no record of a build (after an open): it is built
//!   again through the shared cache.
//!
//! An outline is built from its sources without those that do not fit
//! their Auto-arrange group ([`built_from`]), unless that leaves none.
//!
//! A command that changes nothing must leave every outline exactly as it
//! was, or it records an undo step for nothing. So `D` of a source whose
//! placement is unchanged is exactly the identity, and the carried
//! transform is a pure function of the placements now and at the build:
//! the same inputs always give the same bits. Keep both when changing
//! this code.

use std::collections::BTreeMap;

use flatcraft_core::document::{Document, ObjectId};
use flatcraft_core::transform::Transform;
use kurbo::Affine;

use super::links::{built_from, sources_of};
use super::object::{build, rebase, transform_of};

/// How far a motion may be from rigid, or two motions from each other,
/// and still be carried (per affine coefficient).
pub(crate) const RIGID_EPS: f64 = 1e-9;

/// What the follow pass did that the command's caller should hear of.
#[derive(Debug, Default)]
pub struct Followed {
    /// The outlines that lost their last source and are plain shapes now.
    pub detached: Vec<ObjectId>,
}

/// What one outline needs.
enum Step {
    Leave,
    Carry(Transform),
    Build,
    Detach,
}

/// Brings every linked outline of `doc` up to date with its sources.
pub fn follow(doc: &mut Document) -> Followed {
    let mut followed = Followed::default();
    // Only outlines change here, so what overflows stays the same.
    let overflow = doc.overflow_leaves();
    for i in 0..doc.objects.len() {
        if doc.objects[i].offset.is_none() {
            continue;
        }
        match step(doc, i, &overflow) {
            Step::Leave => {}
            Step::Detach => {
                let o = &mut doc.objects[i];
                o.offset = None;
                rebase(o);
                followed.detached.push(o.id);
            }
            Step::Carry(t) => {
                let o = &mut doc.objects[i];
                o.transform = t;
                if let Some(built) = o.offset.as_mut().and_then(|f| f.basis.0.as_mut()) {
                    built.transform = t;
                }
            }
            Step::Build => {
                let mut o = doc.objects[i].clone();
                let sources = sources_of(doc, &o);
                if let Some(offset) = o.offset.as_mut() {
                    // The listed sources that are gone leave the list.
                    offset
                        .sources
                        .retain(|s| sources.iter().any(|x| x.id == s.object));
                }
                let used = built_from(doc, &o, &overflow);
                build(&mut o, &used);
                doc.objects[i] = o;
            }
        }
    }
    followed
}

/// What the outline at `index` needs (see the module doc).
fn step(doc: &Document, index: usize, overflow: &BTreeMap<ObjectId, ObjectId>) -> Step {
    let o = &doc.objects[index];
    let Some(offset) = o.offset.as_ref() else {
        return Step::Leave;
    };
    let all = sources_of(doc, o);
    if all.is_empty() {
        return Step::Detach;
    }
    if all.len() < offset.sources.len() {
        return Step::Build;
    }
    // A source that starts or stops overflowing changes this list, so the
    // outline is built again.
    let sources = built_from(doc, o, overflow);
    let Some(built) = offset.basis.0.as_ref() else {
        return Step::Build;
    };
    let same_inputs = built.sources.len() == sources.len()
        && built.sources.iter().zip(&sources).all(|(at, now)| {
            at.id == now.id
                && std::sync::Arc::ptr_eq(&at.geometry, &now.geometry)
                && at.cut == now.cut
        });
    if !same_inputs {
        return Step::Build;
    }
    let moves: Vec<Affine> = built
        .sources
        .iter()
        .zip(&sources)
        .map(|(at, now)| {
            let placement = now.transform.affine(now.local_bounds);
            if placement == at.placement {
                Affine::IDENTITY
            } else {
                placement * at.placement.inverse()
            }
        })
        .collect();
    // Back where they were built, after a carry: the outline goes back to
    // its built place too, which the carry wrote over.
    let at_build =
        built.facts.vanished || built.transform == transform_of(Affine::IDENTITY, o.local_bounds);
    if moves.iter().all(|d| *d == Affine::IDENTITY) && o.transform == built.transform && at_build {
        return Step::Leave;
    }
    let d0 = moves[0];
    if !moves.iter().all(|d| rigid(*d) && close(*d, d0)) {
        return Step::Build;
    }
    if built.facts.vanished {
        // An outline with nothing in it has no box to carry, and a rigid
        // move of its sources leaves it empty: it keeps the transform last
        // written, also when a command moved it by itself.
        return if o.transform == built.transform {
            Step::Leave
        } else {
            Step::Carry(built.transform)
        };
    }
    Step::Carry(transform_of(d0, o.local_bounds))
}

/// True when the linear part of `d` is orthonormal: a turn, maybe with a
/// mirror, and no scale or shear.
pub(crate) fn rigid(d: Affine) -> bool {
    let [a, b, c, dd, _, _] = d.as_coeffs();
    (a * a + b * b - 1.0).abs() <= RIGID_EPS
        && (c * c + dd * dd - 1.0).abs() <= RIGID_EPS
        && (a * c + b * dd).abs() <= RIGID_EPS
}

/// True when every coefficient of `a` and `b` agrees.
pub(crate) fn close(a: Affine, b: Affine) -> bool {
    a.as_coeffs()
        .iter()
        .zip(b.as_coeffs())
        .all(|(x, y)| (x - y).abs() <= RIGID_EPS)
}
