//! How a bridge follows the objects it holds when they move.

use flatcraft_core::bridge::Basis;
use flatcraft_core::document::{Document, ObjectId};

/// Records what the bridge `id` is placed against now, so a later change
/// can be told from none. For now nothing is followed: the basis is
/// cleared.
pub fn record(doc: &mut Document, id: ObjectId) {
    if let Some(b) = doc.get_mut(id).and_then(|o| o.bridge.as_mut()) {
        b.basis = Basis(None);
    }
}
