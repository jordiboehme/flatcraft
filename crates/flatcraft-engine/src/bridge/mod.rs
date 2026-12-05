//! Bridges: strips the person draws across a cut. Where a strip crosses
//! waste between kept parts, that waste stays kept, so the parts stay
//! joined.
//!
//! - [`span`]: the pure geometry: the band of a bridge, the waste of the
//!   cut before any bridge, and the spans where a band joins kept to kept.
//! - [`object`]: the bridge object: its centre line, its cache SVG, its
//!   name.
//! - The cut geometry applies the spans as its last layer
//!   (`cutgeom::bridges`).

use flatcraft_core::bridge::Bridge;
use flatcraft_core::document::ObjectId;

use crate::job::JobObject;

pub mod auto;
pub mod follow;
pub mod islands;
pub mod object;
pub mod span;
pub mod units;

pub use span::Status;

/// What changes the cut of a bridge: its points (local mm) and width.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeKey {
    pub points_mm: Vec<[f64; 2]>,
    pub width_mm: f64,
}

/// What the cut and the hints read of a bridge object.
#[derive(Debug, Clone, PartialEq)]
pub struct BridgeFacts {
    pub key: BridgeKey,
    /// True while Auto bridges placed it.
    pub auto: bool,
    /// The objects it held when it was last placed.
    pub hosts: Vec<ObjectId>,
}

impl BridgeFacts {
    pub fn of(b: &Bridge) -> Self {
        Self {
            key: BridgeKey {
                points_mm: b.points_mm.clone(),
                width_mm: b.width_mm,
            },
            auto: b.auto,
            hosts: b.hosts.clone(),
        }
    }
}

/// True if `o` is a bridge: it cuts nothing of its own.
pub fn is_bridge(o: &JobObject) -> bool {
    o.bridge.is_some()
}

/// The points of the bridge `o` placed on the mat, mat mm. Empty for an
/// object that is not a bridge.
pub fn placed_points_of(o: &JobObject) -> Vec<[f64; 2]> {
    let Some(b) = &o.bridge else {
        return Vec::new();
    };
    let affine = o.transform.affine(o.local_bounds);
    b.key
        .points_mm
        .iter()
        .map(|p| {
            let q = affine * kurbo::Point::new(p[0], p[1]);
            [q.x, q.y]
        })
        .collect()
}

/// Making bridges before there is a command for it.
#[doc(hidden)]
pub mod testing {
    use flatcraft_core::document::{Document, ObjectId};

    /// Adds a bridge through `points` (mat mm), `width` mm wide, in front
    /// of every object, and returns its id.
    pub fn add(doc: &mut Document, points: &[[f64; 2]], width: f64) -> ObjectId {
        let name = super::object::free_name(doc);
        let id = doc.take_id();
        doc.objects
            .push(super::object::new_object(id, name, points, width));
        id
    }
}
