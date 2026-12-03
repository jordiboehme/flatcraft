//! Changing picked shapes: a change asked for on the mat becomes the edits
//! of the picked rings in the object's local mm. Only the edits change
//! here; [`super::rebuild`] writes the geometry at the end of the command.

use std::collections::{HashMap, HashSet};

use flatcraft_core::document::Object;
use flatcraft_core::shapes::{RingKey, ShapeEdit, ShapeEdits, ShapeRef, is_identity};
use kurbo::Affine;

use super::apply::{KeyBits, RingEdits, identity_free, key_bits};
use super::view::index_now;

/// The smallest a shape may get, in mm: its larger side on the mat.
pub const MIN_SHAPE_MM: f64 = 0.1;

/// Applies `m`, an affine in mat mm, to the shapes and holes `refs` names
/// (as `crate::commands::shapes::resolve` gives them: none holds another).
/// Each picked ring, and every ring it holds, ends where `m` puts it now;
/// nothing else moves. With `P` the placement and `L = P^-1 * m * P`, a
/// picked ring's own edit `A` becomes `C^-1 * L * C * A`, where `C` is the
/// product of the edits of the rings that hold it. A change that is no
/// change (within `1e-9`) leaves the object as it is.
pub fn transform(o: &mut Object, refs: &[ShapeRef], m: Affine) {
    let p = o.transform.affine(o.local_bounds);
    let l = p.inverse() * m * p;
    if is_identity(&l.as_coeffs()) {
        return;
    }
    let index = index_now(o);
    let mut edits = o.shapes.as_ref().map_or_else(Vec::new, |s| s.edits.clone());
    // The holders' edits: a hole's shape, an island's hole and shape. No
    // picked ring holds another, so they stay as they are below.
    let holders: Vec<Option<(usize, Affine)>> = {
        let looked = RingEdits::new(&index, &edits);
        refs.iter()
            .map(|r| {
                let ring = index.ring_of(*r)?;
                let c = index.rings[ring]
                    .parent
                    .map_or(Affine::IDENTITY, |h| looked.placed(h));
                Some((ring, c))
            })
            .collect()
    };
    let mut at_key = positions(&edits);
    for (ring, c) in holders.into_iter().flatten() {
        let key = index.rings[ring].key;
        let at = position(&at_key, &edits, &key);
        let a = at.map_or(Affine::IDENTITY, |i| edits[i].affine());
        let affine = (c.inverse() * l * c * a).as_coeffs();
        match at {
            Some(i) => edits[i].affine = affine,
            None => {
                if let Some(bits) = key_bits(&key) {
                    at_key.insert(bits, edits.len());
                }
                edits.push(ShapeEdit {
                    ring: key,
                    affine,
                    hidden: false,
                });
            }
        }
    }
    put(o, edits);
}

/// Where each key's first edit is in `edits`.
fn positions(edits: &[ShapeEdit]) -> HashMap<KeyBits, usize> {
    let mut at = HashMap::with_capacity(edits.len());
    for (i, e) in edits.iter().enumerate() {
        if let Some(bits) = key_bits(&e.ring) {
            at.entry(bits).or_insert(i);
        }
    }
    at
}

/// The first edit of `key` in `edits`, as `at` ([`positions`]) has it.
fn position(at: &HashMap<KeyBits, usize>, edits: &[ShapeEdit], key: &RingKey) -> Option<usize> {
    let i = *at.get(&key_bits(key)?)?;
    debug_assert!(edits[i].ring == *key);
    Some(i)
}

/// Hides (`hidden` true) or shows the shapes and holes `refs` names. A ring
/// held by a hidden ring stays hidden with it; showing it changes nothing
/// then.
pub fn set_hidden(o: &mut Object, refs: &[ShapeRef], hidden: bool) {
    let index = index_now(o);
    let mut edits = o.shapes.as_ref().map_or_else(Vec::new, |s| s.edits.clone());
    let mut at_key = positions(&edits);
    for r in refs {
        let Some(ring) = index.ring_of(*r) else {
            continue;
        };
        let key = index.rings[ring].key;
        match position(&at_key, &edits, &key) {
            Some(i) => edits[i].hidden = hidden,
            None if hidden => {
                if let Some(bits) = key_bits(&key) {
                    at_key.insert(bits, edits.len());
                }
                edits.push(ShapeEdit {
                    ring: key,
                    affine: Affine::IDENTITY.as_coeffs(),
                    hidden,
                });
            }
            None => {}
        }
    }
    put(o, edits);
}

/// Puts the shapes and holes `refs` names back where, how big and how
/// turned the base has them; a shape brings its holes back too. An empty
/// `refs` means every shape. With `show` they are shown again as well.
pub fn reset(o: &mut Object, refs: &[ShapeRef], show: bool) {
    let index = index_now(o);
    let Some(shapes) = o.shapes.as_ref() else {
        return;
    };
    let mut edits = shapes.edits.clone();
    let keys: Option<HashSet<_>> = (!refs.is_empty()).then(|| {
        refs.iter()
            .filter_map(|r| {
                let ring = index.ring_of(*r)?;
                // A shape brings its holes; a hole only itself.
                let holes = match r.hole {
                    None => &index.shapes[r.shape - 1].holes[..],
                    Some(_) => &[],
                };
                Some(std::iter::once(ring).chain(holes.iter().copied()))
            })
            .flatten()
            .filter_map(|ring| key_bits(&index.rings[ring].key))
            .collect()
    });
    for e in &mut edits {
        if keys
            .as_ref()
            .is_none_or(|k| key_bits(&e.ring).is_some_and(|b| k.contains(&b)))
        {
            e.affine = Affine::IDENTITY.as_coeffs();
            e.hidden &= !show;
        }
    }
    put(o, edits);
}

/// Writes `edits` into `o` without the ones that change nothing. An object
/// with edits keeps `Some`, an empty list too: the end of the command then
/// writes the base and drops it.
fn put(o: &mut Object, edits: Vec<ShapeEdit>) {
    let edits = identity_free(edits);
    match o.shapes.as_mut() {
        Some(shapes) => shapes.edits = edits,
        None if !edits.is_empty() => {
            o.shapes = Some(ShapeEdits {
                edits,
                basis: Default::default(),
            });
        }
        None => {}
    }
}
