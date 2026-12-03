//! Shapes inside an object: the rings of its base geometry and how they
//! nest.
//!
//! The base geometry (the import or trace, before edits) is read as rings:
//! every subpath of every cut path, closed or open. Rings are flattened
//! only to find their nesting; edits move the real curves.
//!
//! Holes are decided by nesting depth: the depth of a closed ring is the
//! number of other closed rings that hold its first point. Even depth: an
//! outer ring. Odd depth: a hole of the nearest outer ring holding it. An
//! island in a hole (depth 2) is a shape of its own, and every ring follows
//! the rings that hold it. A shape is one outer ring with its holes; an
//! open ring is a shape of its own (a line), never a hole.
//!
//! Paint does not decide it: a traced hole is a path of its own and an SVG
//! "O" is one path with two subpaths, and the same rule finds both. An
//! inner ring of a non-zero path that runs the same way as its outer paints
//! solid, yet it still counts as a hole: it moves like one, and its cut is
//! what it was.
//!
//! Shapes are numbered in base order (the order of their outer ring), holes
//! in their shape.

pub mod apply;
pub mod edit;
pub mod index;
pub mod matching;
pub mod part;
pub mod rebuild;
pub mod view;

pub use index::{compute, index_of, subpaths};
pub use rebuild::{RESET_KEY, Reset, rebuild, rebuild_all};

use flatcraft_core::geometry::CutPath;
use flatcraft_core::shapes::ShapeEdits;

/// What `edits` make of a new base `base` (a trace not applied yet), as a
/// retrace would build it: the edits are found again on `base` and
/// applied. Returns the shown, edited paths (hidden shapes left out) and
/// how many edits would be reset.
pub fn preview(edits: &ShapeEdits, base: &[CutPath]) -> (Vec<CutPath>, usize) {
    let index = compute(base);
    let matched = matching::rematch(&edits.edits, &index);
    let applied = apply::apply(base, &index, &matched.edits);
    (applied.paths, matched.reset)
}
