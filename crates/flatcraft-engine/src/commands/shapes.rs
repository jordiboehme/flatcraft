//! The shapes inside one object: `object.shapes` lists them or picks the
//! one at a point, and the checks every shape command shares.

use flatcraft_core::document::{ObjectId, Source};
use flatcraft_core::shapes::{ShapeEdit, ShapeIndex, ShapeRef};
use flatcraft_path::containment::signed_area;
use kurbo::Point;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{command, rect_json};
use crate::session::{CommandError, Origin, Session};
use crate::shapes::apply::edit_of;
use crate::shapes::view::{PICK_REACH_MM, ShapesView, view_of};

/// Refused: the object is a test pattern.
pub const PATTERN: &str = "A test pattern is made of its tests, so it has no shapes to edit.";
/// Refused: the object is a linked outline.
pub const OUTLINE: &str =
    "An outline follows its original. Edit the original's shapes, and the outline comes along.";
/// Refused: the object is a picture not traced yet.
pub const NOT_TRACED: &str = "Trace the picture first, then its shapes can be edited.";
/// Refused: the id is a group's.
pub const GROUP: &str = "Shapes belong to one object. Give the id of an object, not a group (double-click goes into a group).";

/// Refused: `r` names no shape or hole of the object `name`, whose shapes
/// `index` holds.
pub fn out_of_range(name: &str, r: ShapeRef, index: &ShapeIndex) -> String {
    let count = |n: usize, one: &str, many: &str| match n {
        0 => format!("no {many}"),
        1 => format!("1 {one}"),
        n => format!("{n} {many}"),
    };
    let shape = r.shape.checked_sub(1).and_then(|s| index.shapes.get(s));
    match (r.hole, shape) {
        (Some(h), Some(shape)) => format!(
            "There is no hole {h} in shape {} of '{name}'. It has {}; object.shapes lists them.",
            r.shape,
            count(shape.holes.len(), "hole", "holes"),
        ),
        _ => format!(
            "There is no shape {} in '{name}'. It has {}; object.shapes lists them.",
            r.shape,
            count(index.shapes.len(), "shape", "shapes"),
        ),
    }
}

/// The object `id` and the view of its shapes, for a command that works on
/// them. Refused for a group, a test pattern, a linked outline, a picture
/// not traced yet and an object without lines; `NotFound` when there is no
/// such object.
pub fn target(s: &Session, id: u64) -> Result<(ObjectId, ShapesView), CommandError> {
    let doc = &s.doc().document;
    let oid = ObjectId(id);
    if doc.group_node(oid).is_some() {
        return Err(CommandError::Refused(GROUP.into()));
    }
    let o = doc
        .get(oid)
        .ok_or_else(|| CommandError::NotFound(format!("no object with id {id}")))?;
    if o.test_pattern.is_some() {
        return Err(CommandError::Refused(PATTERN.into()));
    }
    if o.offset.is_some() {
        return Err(CommandError::Refused(OUTLINE.into()));
    }
    if matches!(o.source, Source::Raster { .. }) && o.geometry.is_empty() {
        return Err(CommandError::Refused(NOT_TRACED.into()));
    }
    let view = view_of(o).ok_or_else(|| {
        CommandError::Refused(format!("'{}' has no lines, so it has no shapes.", o.name))
    })?;
    Ok((oid, view))
}

/// `refs` checked against `view`, sorted and without repeats. A ref held by
/// the ring of another given ref is left out: a hole or island moves with
/// the shape or hole that holds it. Refused, naming the first, when a ref
/// is out of range.
pub fn resolve(view: &ShapesView, refs: &[ShapeRef]) -> Result<Vec<ShapeRef>, CommandError> {
    let index = &view.index;
    let mut rings = Vec::with_capacity(refs.len());
    for r in refs {
        let ring = index
            .ring_of(*r)
            .ok_or_else(|| CommandError::Refused(out_of_range(&view.name, *r, index)))?;
        rings.push(ring);
    }
    let mut out: Vec<ShapeRef> = rings
        .iter()
        .filter(|&&ring| !index.holders(ring).iter().any(|h| rings.contains(h)))
        .map(|&ring| index.ref_of(ring))
        .collect();
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// A shape or one of its holes, as `object.shapes` lists them.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeRefParam {
    /// The shape's number, 1-based, as object.shapes lists them. A retrace
    /// or reload can renumber the shapes.
    pub shape: usize,
    /// The hole's number in its shape, 1-based, as object.shapes lists
    /// them; leave it out for the whole shape.
    #[serde(default)]
    pub hole: Option<usize>,
}

impl From<ShapeRefParam> for ShapeRef {
    fn from(p: ShapeRefParam) -> Self {
        ShapeRef {
            shape: p.shape,
            hole: p.hole,
        }
    }
}

// ---------------------------------------------------------------- object.shapes

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapesParams {
    /// The object.
    pub id: u64,
    /// A point on the mat in mm, [x, y]: only the shape or hole a click
    /// there would pick is listed.
    #[serde(default)]
    pub at_mm: Option<[f64; 2]>,
}

fn run_shapes(s: &mut Session, p: ShapesParams, _: Origin) -> Result<Value, CommandError> {
    let (id, view) = target(s, p.id)?;
    let o = s.doc().document.get(id).expect("target found it");
    let edits = o.shapes.as_ref().map_or(&[][..], |e| &e.edits[..]);
    let shapes: Vec<Value> = match p.at_mm {
        None => (1..=view.index.shapes.len())
            .map(|n| shape_json(&view, edits, n, None))
            .collect(),
        Some([x, y]) => view
            .pick_at(Point::new(x, y), PICK_REACH_MM)
            .map(|r| shape_json(&view, edits, r.shape, r.hole))
            .into_iter()
            .collect(),
    };
    Ok(json!({
        "id": p.id,
        "shapes": shapes,
        "edited": edits.len(),
        "hidden": edits.iter().filter(|e| e.hidden).count(),
    }))
}

/// Shape `n` (1-based) of `view` with its holes, or with only hole `only`.
fn shape_json(view: &ShapesView, edits: &[ShapeEdit], n: usize, only: Option<usize>) -> Value {
    let index = &view.index;
    let shape = &index.shapes[n - 1];
    let ring = |r: usize| &view.rings[r];
    let flags = |r: usize| {
        (
            edit_of(index, edits, r).is_some(),
            ring(r).hidden,
            view.box_of(&[ring(r).at]).map(rect_json),
        )
    };
    let holes: Vec<Value> = shape
        .holes
        .iter()
        .enumerate()
        .filter(|(h, _)| only.is_none_or(|o| o == h + 1))
        .map(|(h, &r)| {
            let (edited, hidden, bounds) = flags(r);
            json!({ "hole": h + 1, "bounds_mm": bounds, "edited": edited, "hidden": hidden })
        })
        .collect();
    let outer = ring(shape.outer);
    let area = if outer.closed {
        signed_area(&outer.points).abs()
    } else {
        0.0
    };
    let (edited, hidden, bounds) = flags(shape.outer);
    json!({
        "shape": n,
        "kind": if outer.closed { "shape" } else { "line" },
        "bounds_mm": bounds,
        "area_mm2": area,
        "edited": edited,
        "hidden": hidden,
        "holes": holes,
    })
}

command!(
    ObjectShapes,
    id: "object.shapes",
    title: "Shapes",
    mutates: false,
    params: ShapesParams,
    run: run_shapes,
    description: "Lists the shapes inside one object (reads only). A shape is one closed outer line with its holes, or an open line; an island inside a hole is a shape of its own. Shapes are numbered from 1 in the order of the file or trace, holes from 1 in their shape; the shape commands take these numbers, and a retrace or reload can renumber them. With at_mm ([x, y] on the mat) only what a click there would pick is listed: on a line within 0.5 mm, the shape of that line, or the hole alone when it is a hole's line; else the shape whose fill holds the point, or the hole alone when the point is inside a hole; hidden shapes are picked too; nothing there gives shapes: []. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a picture not traced yet and an object without lines. Returns {id, shapes: [{shape, kind: shape|line, bounds_mm: {x0,y0,x1,y1} (on the mat, where it is now, of its outer line), area_mm2 (inside its outer line, holes not taken off; 0 for a line), edited (it has a change of its own: moved, resized, turned or hidden), hidden (not cut: hidden itself or with the shape or hole that holds it), holes: [{hole, bounds_mm, edited, hidden}] (with at_mm on a hole: only that hole)}], edited (how many shapes and holes have a change of their own), hidden (how many of them are hidden themselves)}.",
);
