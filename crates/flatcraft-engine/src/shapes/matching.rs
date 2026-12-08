//! Finding shape edits again on a new base (a new trace, a reloaded or
//! relinked file, an opened project).
//!
//! Each edit is matched on its own, so one changed shape does not cost the
//! other edits. A ring of the new base is a candidate for an edit when it
//! is the same kind of ring (`hole` and `closed`), at nearly the same place
//! and of nearly the same size and measure. Every edit takes its nearest
//! free candidate, and no two edits take one ring. An edit with no
//! candidate is reset.

use std::collections::HashMap;

use flatcraft_core::shapes::{Ring, RingKey, ShapeEdit, ShapeIndex};

use super::apply::{KeyBits, key_bits};

/// The least distance in mm a ring's centre may move and still match. The
/// ring's own larger side caps the design-based limit, but never below
/// this. Tunable; a wrong reset is covered by the notice with Undo.
pub const MATCH_PLACE_MIN_MM: f64 = 0.5;
/// The part of the new base box's diagonal a ring's centre may move and
/// still match, when that is more than [`MATCH_PLACE_MIN_MM`]. Tunable; a
/// wrong reset is covered by the notice with Undo.
pub const MATCH_PLACE_FRACTION: f64 = 0.02;
/// The least change in mm of each box side that still matches. It also
/// sets the least measure change: an edge moved evenly by this much (a
/// closed ring's area by this times its perimeter, a line's length by twice
/// this) still matches, so small and thin rings survive a retrace that
/// shifts every edge a little. Tunable; a wrong reset is covered by the
/// notice with Undo.
pub const MATCH_SIZE_MIN_MM: f64 = 0.2;
/// The part of the edit's box side that side may change and still match,
/// when that is more than [`MATCH_SIZE_MIN_MM`]. Tunable; a wrong reset is
/// covered by the notice with Undo.
pub const MATCH_SIZE_FRACTION: f64 = 0.05;
/// The part of the edit's measure (area of a closed ring, length of an
/// open one) that may change and still match. Tunable; a wrong reset is
/// covered by the notice with Undo.
pub const MATCH_MEASURE_FRACTION: f64 = 0.05;

/// The edits found again on a new base: `kept` of them, with the new
/// rings' keys, in their old order; `reset` were removed.
#[derive(Debug, Clone, PartialEq)]
pub struct Matched {
    pub edits: Vec<ShapeEdit>,
    pub reset: usize,
    pub kept: usize,
}

/// The centre distance from `key` to `ring` when the ring still matches
/// it: the same `hole` and `closed`, each box side and the measure within
/// their limits, and the centre within `place_mm`, capped by the key's
/// larger side (at least [`MATCH_PLACE_MIN_MM`]) so an edit never jumps to
/// a twin ring a few of its own sizes away. `None` otherwise, and always
/// for a key with a number that is not finite.
pub fn candidate(key: &RingKey, ring: &Ring, place_mm: f64) -> Option<f64> {
    let new = &ring.key;
    if key.hole != new.hole || key.closed != new.closed {
        return None;
    }
    let distance = (new.centre_mm[0] - key.centre_mm[0]).hypot(new.centre_mm[1] - key.centre_mm[1]);
    let size_ok = (0..2).all(|i| {
        let limit = MATCH_SIZE_MIN_MM.max(MATCH_SIZE_FRACTION * key.size_mm[i].abs());
        (new.size_mm[i] - key.size_mm[i]).abs() <= limit
    });
    let [w, h] = key.size_mm.map(f64::abs);
    let measure_floor = if key.closed {
        MATCH_SIZE_MIN_MM * 2.0 * (w + h)
    } else {
        2.0 * MATCH_SIZE_MIN_MM
    };
    let measure_limit = (MATCH_MEASURE_FRACTION * key.measure.abs()).max(measure_floor);
    let measure_ok = (new.measure - key.measure).abs() <= measure_limit;
    let place = place_mm.min(w.max(h).max(MATCH_PLACE_MIN_MM));
    (distance <= place && size_ok && measure_ok).then_some(distance)
}

/// How far a ring's centre may move and still match on the base `index`:
/// [`MATCH_PLACE_FRACTION`] of its box's diagonal, at least
/// [`MATCH_PLACE_MIN_MM`] (also for an empty or zero box).
pub fn place_limit(index: &ShapeIndex) -> f64 {
    let diagonal = index.bounds().map_or(0.0, |b| b.width().hypot(b.height()));
    MATCH_PLACE_MIN_MM.max(MATCH_PLACE_FRACTION * diagonal)
}

/// `edits` matched to the new base `new` by their keys ([`rematch_keys`]):
/// each found edit takes its ring's key. An edit with no free candidate is
/// removed and counted in `reset`.
pub fn rematch(edits: &[ShapeEdit], new: &ShapeIndex) -> Matched {
    let keys: Vec<RingKey> = edits.iter().map(|e| e.ring).collect();
    let ring_of = rematch_keys(&keys, new);
    let kept: Vec<ShapeEdit> = edits
        .iter()
        .zip(&ring_of)
        .filter_map(|(edit, r)| {
            Some(ShapeEdit {
                ring: new.rings[(*r)?].key,
                ..edit.clone()
            })
        })
        .collect();
    Matched {
        reset: edits.len() - kept.len(),
        kept: kept.len(),
        edits: kept,
    }
}

/// The ring of the new base `new` each of `keys` names, `None` for a key
/// not found. First, in key order, a key that equals a ring's key exactly
/// takes that ring (the first free one in base order): the same base read
/// again, as on the first build. Then all (key, candidate) pairs of the
/// other keys and the free rings are taken nearest first, then in the new
/// base's ring order, then in key order; each key takes its nearest ring
/// that no other key took.
pub fn rematch_keys(keys: &[RingKey], new: &ShapeIndex) -> Vec<Option<usize>> {
    let mut ring_of: Vec<Option<usize>> = vec![None; keys.len()];
    let mut taken = vec![false; new.rings.len()];
    let mut exact: HashMap<KeyBits, Vec<usize>> = HashMap::new();
    for (r, ring) in new.rings.iter().enumerate().rev() {
        if let Some(bits) = key_bits(&ring.key) {
            exact.entry(bits).or_default().push(r);
        }
    }
    for (e, key) in keys.iter().enumerate() {
        // Each list runs back to front, so `pop` gives base order.
        if let Some(r) = key_bits(key)
            .and_then(|b| exact.get_mut(&b))
            .and_then(Vec::pop)
        {
            ring_of[e] = Some(r);
            taken[r] = true;
        }
    }

    let place = place_limit(new);
    let (ring_of_ref, taken_ref) = (&ring_of, &taken);
    let mut pairs: Vec<(f64, usize, usize)> = keys
        .iter()
        .enumerate()
        .filter(|(e, _)| ring_of_ref[*e].is_none())
        .flat_map(|(e, key)| {
            new.rings
                .iter()
                .enumerate()
                .filter(|(r, _)| !taken_ref[*r])
                .filter_map(move |(r, ring)| Some((candidate(key, ring, place)?, r, e)))
        })
        .collect();
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));

    for (_, r, e) in pairs {
        if ring_of[e].is_none() && !taken[r] {
            ring_of[e] = Some(r);
            taken[r] = true;
        }
    }
    ring_of
}

/// The ring of `index` nearest to `key` that still matches it, the first in
/// base order at the same distance; `None` when none does.
pub fn find_ring(key: &RingKey, index: &ShapeIndex) -> Option<usize> {
    let place = place_limit(index);
    index
        .rings
        .iter()
        .enumerate()
        .filter_map(|(r, ring)| Some((r, candidate(key, ring, place)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(r, _)| r)
}

/// Finds rings of one index by key: a key that equals a ring's key exactly
/// (as after any build on the same base) is looked up at once and names
/// that ring, the first in base order; any other is searched with
/// [`find_ring`].
#[derive(Debug, Clone, Default)]
pub struct RingFinder {
    exact: HashMap<KeyBits, usize>,
}

impl RingFinder {
    pub fn new(index: &ShapeIndex) -> Self {
        let mut exact = HashMap::with_capacity(index.rings.len());
        for (r, ring) in index.rings.iter().enumerate() {
            if let Some(bits) = key_bits(&ring.key) {
                // The first in base order, as `find_ring` takes it.
                exact.entry(bits).or_insert(r);
            }
        }
        RingFinder { exact }
    }

    /// The ring of `index` (the one this was made for) that `key` names.
    pub fn find(&self, key: &RingKey, index: &ShapeIndex) -> Option<usize> {
        key_bits(key)
            .and_then(|b| self.exact.get(&b).copied())
            .or_else(|| find_ring(key, index))
    }
}
