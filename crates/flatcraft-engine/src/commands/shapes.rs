//! The shapes inside one object: `object.shapes` lists them or picks the
//! one at a point, `shape.move`, `shape.scale` and `shape.rotate` change
//! them, `shape.hide`, `shape.show` and `shape.reset` hide them or put them
//! back, `object.break_apart` splits objects into one object per shape,
//! and the checks every shape command shares.

use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId, Source};
use flatcraft_core::geometry::{self, CutPath};
use flatcraft_core::line_style::{LineStyle, RingId, StyleBasis};
use flatcraft_core::offset::OffsetSource;
use flatcraft_core::shapes::{ShapeEdit, ShapeIndex, ShapeRef, is_identity};
use flatcraft_path::containment::signed_area;
use kurbo::{Affine, Point, Rect, Shape, Vec2};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::{About, Anchor, check_angle};
use super::{command, ids_json, normalize_deg, resolve_ids};
use crate::auto_group::copies::BREAK_IN_COPY;
use crate::memo;
use crate::offset::object::rebase;
use crate::session::{CommandError, Origin, Session};
use crate::shapes::apply::RingEdits;
use crate::shapes::edit::{MIN_SHAPE_MM, reset, set_hidden, transform};
use crate::shapes::part::{MAX_PARTS, hidden_shapes, page_of, part_svg, parts_at_most};
use crate::shapes::view::{
    PICK_REACH_MM, SAME_TURN_DEG, ShapesView, base_now, free_aspect, index_now, view_of,
};

/// Refused: the object is a test pattern.
pub const PATTERN: &str = "A test pattern is made of its tests, so it has no shapes to edit.";
/// Refused: the object is a linked outline.
pub const OUTLINE: &str =
    "An outline follows its original. Edit the original's shapes, and the outline comes along.";
/// Refused: the object is a picture not traced yet.
pub const NOT_TRACED: &str = "Trace the picture first, then its shapes can be edited.";
/// Refused: the id is a group's.
pub const GROUP: &str = "Shapes belong to one object. Give the id of an object, not a group (double-click goes into a group).";
/// Refused: width and height apart on a shape not turned by a multiple of
/// 90 degrees on the mat.
pub const TURNED: &str = "A turned shape keeps its proportions: change width and height together, or turn it back to a multiple of 90 degrees first.";
/// Refused: a factor or size that is not a finite number above 0.
pub const NOT_POSITIVE: &str = "The new size must be a number above 0.";

/// Not broken apart: the object is a linked outline.
pub const BREAK_OUTLINE: &str = "An outline follows its original. Detach it first.";

/// Not broken apart: the object has a projection in another step, or is
/// one (lines moved to another step), which the parts could not follow.
pub const BREAK_PROJECTED: &str =
    "Some lines of this object are cut in another step. Move them back first, then break it apart.";

/// Refused: the object `name` has no rings, so no shapes.
pub fn no_lines(name: &str) -> String {
    format!("'{name}' has no lines, so it has no shapes.")
}

/// Not broken apart: the object `name` has one part only.
pub fn break_single(name: &str) -> String {
    format!("'{name}' has only one shape, so there is nothing to break apart.")
}

/// Not broken apart: the object `name` has `n` shown shapes, which make
/// more than [`MAX_PARTS`] parts.
pub fn break_too_many(name: &str, n: usize) -> String {
    format!(
        "'{name}' has {n} shapes. Break apart makes at most {MAX_PARTS} objects. Trace again with a larger despeckle, or hide the small shapes first."
    )
}

/// Refused: the change makes a shape of `name` smaller than
/// [`MIN_SHAPE_MM`].
pub fn too_small(name: &str) -> String {
    format!("That makes a shape of '{name}' smaller than 0.1 mm. Pick a larger size.")
}

/// Refused: hiding would leave no shape of `name` shown.
pub fn last_shape(name: &str) -> String {
    format!("That is the last shape of '{name}'. Delete the object instead.")
}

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
/// them. Refused for a group, a test pattern, a linked outline, a text, a
/// basic shape, a picture not traced yet and an object without lines; `NotFound` when there is no
/// such object.
pub fn target(s: &Session, id: u64) -> Result<(ObjectId, ShapesView), CommandError> {
    target_with(s, id, false)
}

/// [`target`] for the commands that list the lines or set their styles: a
/// basic shape passes, since only its line styles change.
pub fn target_for_styles(s: &Session, id: u64) -> Result<(ObjectId, ShapesView), CommandError> {
    target_with(s, id, true)
}

fn target_with(
    s: &Session,
    id: u64,
    basic_shape: bool,
) -> Result<(ObjectId, ShapesView), CommandError> {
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
    if o.bridge.is_some() {
        return Err(CommandError::Refused(super::bridge::NO_CUT.into()));
    }
    if o.offset.is_some() {
        return Err(CommandError::Refused(OUTLINE.into()));
    }
    if o.text.is_some() {
        return Err(CommandError::Refused(crate::text::TEXT_NO_SHAPES.into()));
    }
    if o.basic_shape.is_some() && !basic_shape {
        return Err(CommandError::Refused(
            crate::basic_shape::CONVERT_FIRST.into(),
        ));
    }
    if matches!(o.source, Source::Raster { .. }) && o.geometry.is_empty() {
        return Err(CommandError::Refused(NOT_TRACED.into()));
    }
    let view = view_of(o).ok_or_else(|| CommandError::Refused(no_lines(&o.name)))?;
    Ok((oid, view))
}

/// `refs` checked against `view`, sorted and without repeats. A ref held by
/// the ring of another given ref is left out: a hole or island moves with
/// the shape or hole that holds it. Refused, naming the first, when a ref
/// is out of range.
pub fn resolve(view: &ShapesView, refs: &[ShapeRef]) -> Result<Vec<ShapeRef>, CommandError> {
    let index = &view.index;
    let mut rings = Vec::with_capacity(refs.len());
    let mut given = vec![false; index.rings.len()];
    for r in refs {
        let ring = index
            .ring_of(*r)
            .ok_or_else(|| CommandError::Refused(out_of_range(&view.name, *r, index)))?;
        rings.push(ring);
        given[ring] = true;
    }
    let mut out: Vec<ShapeRef> = rings
        .iter()
        .filter(|&&ring| !index.holders(ring).iter().any(|&h| given[h]))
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
    let (id, view) = target_for_styles(s, p.id)?;
    let o = s.doc().document.get(id).expect("target found it");
    let edits = o.shapes.as_ref().map_or(&[][..], |e| &e.edits[..]);
    let looked = RingEdits::new(&view.index, edits);
    let shapes: Vec<Value> = match p.at_mm {
        None => (1..=view.index.shapes.len())
            .map(|n| shape_json(o, &view, &looked, n, None))
            .collect(),
        Some([x, y]) => view
            .pick_at(Point::new(x, y), PICK_REACH_MM)
            .map(|r| shape_json(o, &view, &looked, r.shape, r.hole))
            .into_iter()
            .collect(),
    };
    Ok(json!({
        "id": p.id,
        "shapes": shapes,
        "edited": edits.len(),
        "hidden": looked.hidden_count(&view.index),
    }))
}

/// Shape `n` (1-based) of `view` (the view of `o`) with its holes, or with
/// only hole `only`.
fn shape_json(
    o: &Object,
    view: &ShapesView,
    edits: &RingEdits,
    n: usize,
    only: Option<usize>,
) -> Value {
    let index = &view.index;
    let shape = &index.shapes[n - 1];
    let ring = |r: usize| &view.rings[r];
    let flags = |r: usize| {
        (
            edits.own(r).is_some(),
            ring(r).hidden,
            view.box_of(&[ring(r).at]).map(box_json),
        )
    };
    let style = |r: usize| super::line_styles::ring_style_json(o, index, r);
    let holes: Vec<Value> = shape
        .holes
        .iter()
        .enumerate()
        .filter(|(h, _)| only.is_none_or(|o| o == h + 1))
        .map(|(h, &r)| {
            let (edited, hidden, bounds) = flags(r);
            json!({
                "hole": h + 1,
                "bounds_mm": bounds,
                "edited": edited,
                "hidden": hidden,
                "line_style": style(r),
            })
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
        "area_mm2": round3(area),
        "edited": edited,
        "hidden": hidden,
        "line_style": style(shape.outer),
        "holes": holes,
    })
}

/// `v` rounded to 0.001, never `-0`.
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0 + 0.0
}

/// A box on the mat as replies give it, each side rounded to 0.001 mm.
fn box_json(r: Rect) -> Value {
    json!({ "x0": round3(r.x0), "y0": round3(r.y0), "x1": round3(r.x1), "y1": round3(r.y1) })
}

command!(
    ObjectShapes,
    id: "object.shapes",
    title: "Shapes",
    mutates: false,
    params: ShapesParams,
    run: run_shapes,
    description: "Lists the shapes inside one object (reads only). A shape is one closed outer line with its holes, or an open line; an island inside a hole is a shape of its own. Shapes are numbered from 1 in the order of the file or trace, holes from 1 in their shape; the shape commands take these numbers, and a retrace or reload can renumber them. With at_mm ([x, y] on the mat) only what a click there would pick is listed: on a line within 0.5 mm, the shape of that line, or the hole alone when it is a hole's line; else the shape whose fill holds the point, or the hole alone when the point is inside a hole; hidden shapes are picked too; nothing there gives shapes: []. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths), a picture not traced yet and an object without lines. A basic shape (see object.add_basic_shape) is listed too, so its lines can get a style of their own (shape.set_line_style); moving, resizing, turning or hiding its shapes stays refused (\"Convert to paths to move parts of a shape.\": object.text_to_paths). Returns {id, shapes: [{shape, kind: shape|line, bounds_mm: {x0,y0,x1,y1} (on the mat, where it is now, of its outer line; rounded to 0.001 mm), area_mm2 (inside its outer line, holes not taken off; 0 for a line; rounded to 0.001), edited (it has a change of its own: moved, resized, turned or hidden), hidden (not cut: hidden itself or with the shape or hole that holds it), line_style (the style of its outer line: \"object\" when it has the object's style, else its own {kind, ...} with its lengths, see shape.set_line_style), holes: [{hole, bounds_mm, edited, hidden, line_style}] (with at_mm on a hole: only that hole)}], edited (how many shapes and holes have a change of their own), hidden (how many of them are hidden themselves)}.",
);

// ---------------------------------------------------------------- shape edits

/// The object `id` with the view of its shapes and `shapes` resolved
/// against it ([`resolve`]); refused for an empty list.
fn picked(
    s: &Session,
    id: u64,
    shapes: &[ShapeRefParam],
) -> Result<(ObjectId, ShapesView, Vec<ShapeRef>), CommandError> {
    let (oid, view) = target(s, id)?;
    if shapes.is_empty() {
        return Err(CommandError::InvalidParams(
            "give at least one shape in shapes; object.shapes lists them".into(),
        ));
    }
    let refs: Vec<ShapeRef> = shapes.iter().map(|&r| r.into()).collect();
    let refs = resolve(&view, &refs)?;
    Ok((oid, view, refs))
}

/// The box of `refs` in `view`; every resolved ref names a ring, so there
/// is one.
fn box_of(view: &ShapesView, refs: &[ShapeRef]) -> Rect {
    view.box_of(refs).unwrap_or(Rect::ZERO)
}

/// Applies each `(refs, m)` change to object `id` ([`transform`]), gives
/// the edits to its linked copies, and builds the reply: the object, the
/// shapes `picked` and their box on the mat after the change.
fn change(
    s: &mut Session,
    id: ObjectId,
    changes: &[(Vec<ShapeRef>, Affine)],
    picked: &[ShapeRef],
) -> Result<Value, CommandError> {
    let doc = &mut s.doc_mut().document;
    let o = doc
        .get_mut(id)
        .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", id.0)))?;
    for (refs, m) in changes {
        transform(o, refs, *m);
    }
    doc.spread_shared(id);
    let o = doc.get(id).expect("changed above");
    let bounds = view_of(o).and_then(|v| v.box_of(picked)).map(box_json);
    Ok(json!({ "id": id.0, "shapes": picked, "bounds_mm": bounds }))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeMoveParams {
    /// The object.
    pub id: u64,
    /// The shapes and holes to move, as object.shapes lists them. A hole or
    /// island given with the shape or hole that holds it moves once, with it.
    pub shapes: Vec<ShapeRefParam>,
    /// Relative move along x in mm (right is positive), at most 10000 either way.
    #[schemars(range(min = -10000, max = 10000))]
    pub dx_mm: Option<f64>,
    /// Relative move along y in mm (down is positive), at most 10000 either way.
    #[schemars(range(min = -10000, max = 10000))]
    pub dy_mm: Option<f64>,
    /// Absolute target [x, y] in mm for the centre of the shapes' common bounding box. Do not combine with dx_mm/dy_mm or x_mm/y_mm. At most 1 km (1000000 mm) either way.
    #[schemars(inner(range(min = -1e6, max = 1e6)))]
    pub center_mm: Option<[f64; 2]>,
    /// Absolute target in mm for the left edge of the shapes' common bounding box. A missing y_mm keeps the box's top where it is. Do not combine with dx_mm/dy_mm or center_mm. At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub x_mm: Option<f64>,
    /// Absolute target in mm for the top edge of the shapes' common bounding box. A missing x_mm keeps the box's left edge where it is. At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub y_mm: Option<f64>,
    /// Merges this move into the undo step of the move just before it when that one had the same key, the same object and the same shapes, and nothing else changed the document in between. For a burst of small moves (arrow-key nudges) that the person undoes as one.
    pub coalesce_key: Option<String>,
}

fn run_shape_move(s: &mut Session, p: ShapeMoveParams, _: Origin) -> Result<Value, CommandError> {
    let (id, view, refs) = picked(s, p.id, &p.shapes)?;
    let relative = p.dx_mm.is_some() || p.dy_mm.is_some();
    let corner = p.x_mm.is_some() || p.y_mm.is_some();
    let common = box_of(&view, &refs);
    let delta = match (relative, p.center_mm, corner) {
        (false, None, false) => {
            return Err(CommandError::InvalidParams(
                "give dx_mm/dy_mm for a relative move, or center_mm or x_mm/y_mm for an absolute one"
                    .into(),
            ));
        }
        (true, None, false) => Vec2::new(p.dx_mm.unwrap_or(0.0), p.dy_mm.unwrap_or(0.0)),
        (false, Some([x, y]), false) => Point::new(x, y) - common.center(),
        (false, None, true) => Vec2::new(
            p.x_mm.map_or(0.0, |x| x - common.x0),
            p.y_mm.map_or(0.0, |y| y - common.y0),
        ),
        _ => {
            return Err(CommandError::InvalidParams(
                "give only one of dx_mm/dy_mm, center_mm and x_mm/y_mm".into(),
            ));
        }
    };
    if !(delta.x.is_finite() && delta.y.is_finite()) {
        return Err(CommandError::InvalidParams(
            "the target must be a finite number".into(),
        ));
    }
    let reply = change(s, id, &[(refs.clone(), Affine::translate(delta))], &refs)?;
    if let Some(key) = p.coalesce_key {
        // Nudges of other shapes start a step of their own.
        s.coalesce_with(format!("{key}|{refs:?}"), vec![id]);
    }
    Ok(reply)
}

command!(
    ShapeMove,
    id: "shape.move",
    title: "Move shape",
    mutates: true,
    params: ShapeMoveParams,
    run: run_shape_move,
    description: "Moves shapes or holes inside one object, as object.move moves objects: relative with dx_mm and dy_mm (a missing one is 0), or absolute: center_mm [x, y] puts the centre of the picked shapes' common bounding box there, and x_mm and/or y_mm put its top-left corner there (a missing one keeps that edge). shapes lists them as object.shapes numbers them: {shape} for a shape (it brings its holes and the islands in them), {shape, hole} for one hole (it brings the islands in it). The rest of the object stays where it is; the object stays one object, with its settings and linked copies. Units mm, origin the 0,0 of the grid printed on the mat, x right, y down. One undo step, except with coalesce_key: a move with the same key, the same object and the same shapes as the move just before it, with no other change of the document in between, joins that move's undo step (the window's arrow-key nudges do this). Linked copies (see object.copies) share their shapes: all of them change in the same step, each as it lies. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths), a basic shape (see object.add_basic_shape; \"Convert to paths to move parts of a shape.\": object.text_to_paths), a picture not traced yet, an object without lines, a shape or hole that does not exist, and a move that would put a shape more than 1 km away. Returns {id, shapes: [{shape, hole?}] (the shapes moved; one held by another given one is left out), bounds_mm: {x0,y0,x1,y1} (their common box on the mat after the move, rounded to 0.001 mm)}.",
);

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeScaleParams {
    /// The object.
    pub id: u64,
    /// The shapes and holes to resize, as object.shapes lists them. A hole
    /// or island given with the shape or hole that holds it changes once, with it.
    pub shapes: Vec<ShapeRefParam>,
    /// Uniform scale factor, for example 2 doubles the size. Do not combine with width_mm/height_mm.
    pub factor: Option<f64>,
    /// Target width in mm of the shapes' common bounding box on the mat.
    pub width_mm: Option<f64>,
    /// Target height in mm of the shapes' common bounding box on the mat.
    pub height_mm: Option<f64>,
    /// Keep the proportions (default true). With only one of width_mm/height_mm the shapes scale uniformly; with both they fit inside them. With false only the given sides change, which needs every picked shape, and every hole and island that changes with it, turned on the mat by a multiple of 90 degrees.
    #[serde(default = "default_true")]
    pub keep_aspect: bool,
    /// Point of the common bounding box that stays fixed (default center).
    #[serde(default)]
    pub anchor: Anchor,
}

fn default_true() -> bool {
    true
}

/// A scale ratio: `target` over `have`, refused when there is no size to
/// scale from.
fn ratio(target: Option<f64>, have: f64, what: &str) -> Result<Option<f64>, CommandError> {
    match target {
        None => Ok(None),
        Some(_) if have <= 1e-12 => Err(CommandError::InvalidParams(format!(
            "the picked shapes have no {what}, so their {what} cannot be set"
        ))),
        Some(t) => Ok(Some(t / have)),
    }
}

fn run_shape_scale(s: &mut Session, p: ShapeScaleParams, _: Origin) -> Result<Value, CommandError> {
    let (id, view, refs) = picked(s, p.id, &p.shapes)?;
    for v in [p.factor, p.width_mm, p.height_mm].into_iter().flatten() {
        if !(v.is_finite() && v > 0.0) {
            return Err(CommandError::InvalidParams(NOT_POSITIVE.into()));
        }
    }
    let sized = p.width_mm.is_some() || p.height_mm.is_some();
    if p.factor.is_some() == sized {
        return Err(CommandError::InvalidParams(
            "give either factor, or width_mm and/or height_mm".into(),
        ));
    }
    let old = box_of(&view, &refs);
    let (fx, fy) = match p.factor {
        Some(f) => (f, f),
        None => {
            let rw = ratio(p.width_mm, old.width(), "width")?;
            let rh = ratio(p.height_mm, old.height(), "height")?;
            if p.keep_aspect {
                let f = match (rw, rh) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => 1.0,
                };
                (f, f)
            } else {
                (rw.unwrap_or(1.0), rh.unwrap_or(1.0))
            }
        }
    };
    // Width and height apart only when every ring that changes is
    // straight on the mat, the holes and islands of the picked shapes too:
    // no shear.
    if fx != fy && !free_aspect(&view, &refs) {
        return Err(CommandError::Refused(TURNED.into()));
    }
    for r in &refs {
        let b = box_of(&view, &[*r]);
        if (b.width() * fx).max(b.height() * fy) < MIN_SHAPE_MM {
            return Err(CommandError::Refused(too_small(&view.name)));
        }
    }
    let at = p.anchor.point(old).to_vec2();
    let m = Affine::translate(at) * Affine::scale_non_uniform(fx, fy) * Affine::translate(-at);
    change(s, id, &[(refs.clone(), m)], &refs)
}

command!(
    ShapeScale,
    id: "shape.scale",
    title: "Resize shape",
    mutates: true,
    params: ShapeScaleParams,
    run: run_shape_scale,
    description: "Resizes shapes or holes inside one object, as object.scale with group true resizes objects: the picked shapes' common bounding box on the mat scales about its anchor (center, top_left, top_right, bottom_left, bottom_right, or the middle of one edge: top, bottom, left, right; default center). Either a uniform factor, or width_mm and/or height_mm for that box in mm. keep_aspect (default true) scales uniformly: with one size given it follows that size, with both it fits inside them. With keep_aspect false only the given sides change; this needs every picked shape, and every hole and island that changes with it, turned on the mat by a multiple of 90 degrees, else it is refused (a shape is never sheared). shapes lists them as object.shapes numbers them: {shape} for a shape (with its holes and the islands in them), {shape, hole} for one hole (with the islands in it). The rest of the object stays as it is. Origin the 0,0 of the grid printed on the mat, y down. One undo step. Linked copies (see object.copies) share their shapes and change in the same step. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths), a basic shape (see object.add_basic_shape; \"Convert to paths to move parts of a shape.\": object.text_to_paths), a picture not traced yet, an object without lines, a shape or hole that does not exist, a factor or size that is not a number above 0, a size that makes a picked shape smaller than 0.1 mm (its larger side on the mat), and one that puts a shape more than 1 km away. Returns {id, shapes: [{shape, hole?}], bounds_mm: {x0,y0,x1,y1} (their common box on the mat after the change, rounded to 0.001 mm)}.",
);

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeRotateParams {
    /// The object.
    pub id: u64,
    /// The shapes and holes to turn, as object.shapes lists them. A hole or
    /// island given with the shape or hole that holds it turns once, with it.
    pub shapes: Vec<ShapeRefParam>,
    /// Angle in degrees, clockwise on screen, added to the shapes' turn, at most 360 either way. Give this or angle_deg.
    #[serde(default)]
    #[schemars(range(min = -360, max = 360))]
    pub degrees: Option<f64>,
    /// Absolute angle in degrees, clockwise on screen: the turn on the mat since the trace or import that the picked shapes get. Full turns are removed, so 735 is 15 and -90 is 270. At most 1e9 either way. Give this or degrees.
    #[serde(default)]
    #[schemars(range(min = -1e9, max = 1e9))]
    pub angle_deg: Option<f64>,
    /// group (default): turn the picked shapes as one about the centre of their common bounding box; with angle_deg they must be turned alike. each: turn each about the centre of its own box.
    #[serde(default)]
    pub about: Option<About>,
}

fn run_shape_rotate(
    s: &mut Session,
    p: ShapeRotateParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let (id, view, refs) = picked(s, p.id, &p.shapes)?;
    let each = p.about == Some(About::Each);
    let (degrees, absolute) = match (p.degrees, p.angle_deg) {
        (Some(d), None) => (d, false),
        (None, Some(a)) => (a, true),
        _ => {
            return Err(CommandError::InvalidParams(
                "give degrees for a relative turn or angle_deg for an absolute angle, not both"
                    .into(),
            ));
        }
    };
    check_angle(degrees)?;
    // One change per unit: each shape on its own, or all of them as one
    // about their common box.
    let units: Vec<Vec<ShapeRef>> = if each {
        refs.iter().map(|r| vec![*r]).collect()
    } else {
        vec![refs.clone()]
    };
    let mut changes = Vec::with_capacity(units.len());
    for unit in units {
        let by = if absolute {
            let now = view.angle_of(&unit).ok_or_else(|| {
                CommandError::InvalidParams(
                    "the picked shapes are turned differently, so they have no one angle to set; use about: each to give each the angle"
                        .into(),
                )
            })?;
            let by = normalize_deg(degrees) - now;
            // Already at the angle: no change, so no undo step.
            let off = by.rem_euclid(360.0);
            if off.min(360.0 - off) <= SAME_TURN_DEG {
                continue;
            }
            by
        } else {
            degrees
        };
        let centre = box_of(&view, &unit).center();
        changes.push((unit, Affine::rotate_about(by.to_radians(), centre)));
    }
    change(s, id, &changes, &refs)
}

command!(
    ShapeRotate,
    id: "shape.rotate",
    title: "Turn shape",
    mutates: true,
    params: ShapeRotateParams,
    run: run_shape_rotate,
    description: "Turns shapes or holes inside one object, as object.rotate turns objects: by degrees, added to their turn, or to angle_deg, the turn on the mat since the trace or import that they get (give one of the two). Positive is clockwise on screen (y points down). degrees is at most 360 either way, angle_deg at most 1e9 either way; full turns are removed. about: group (default) turns the picked shapes as one about the centre of their common bounding box (with angle_deg they must be turned alike; else use each); each turns each about the centre of its own box, and with angle_deg each gets that angle. shapes lists them as object.shapes numbers them: {shape} for a shape (with its holes and the islands in them), {shape, hole} for one hole (with the islands in it). The rest of the object stays as it is. Positions in mm, origin the 0,0 of the grid printed on the mat. One undo step; a turn that changes nothing records none. Linked copies (see object.copies) share their shapes and change in the same step. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths), a basic shape (see object.add_basic_shape; \"Convert to paths to move parts of a shape.\": object.text_to_paths), a picture not traced yet, an object without lines, a shape or hole that does not exist, angle_deg with about group on shapes turned differently, and a turn that puts a shape more than 1 km away. Returns {id, shapes: [{shape, hole?}], bounds_mm: {x0,y0,x1,y1} (their common box on the mat after the turn, rounded to 0.001 mm)}.",
);

// ---------------------------------------------------------------- hide, show, reset

/// `refs` checked against `view`, sorted and without repeats; unlike
/// [`resolve`], a ref held by another given one stays: showing or putting
/// back a shape does not show or put back the islands in it. Refused,
/// naming the first, when a ref is out of range.
fn checked(view: &ShapesView, refs: &[ShapeRefParam]) -> Result<Vec<ShapeRef>, CommandError> {
    let mut out = Vec::with_capacity(refs.len());
    for &r in refs {
        let r = ShapeRef::from(r);
        if view.index.ring_of(r).is_none() {
            return Err(CommandError::Refused(out_of_range(
                &view.name,
                r,
                &view.index,
            )));
        }
        out.push(r);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// The refs of the rings of `view` whose own edit `pick` takes, in base
/// order.
fn with_edit(
    s: &Session,
    id: ObjectId,
    view: &ShapesView,
    pick: impl Fn(&ShapeEdit) -> bool,
) -> Vec<ShapeRef> {
    let o = s.doc().document.get(id).expect("target found it");
    let edits = o.shapes.as_ref().map_or(&[][..], |e| &e.edits[..]);
    let edits = RingEdits::new(&view.index, edits);
    let mut out: Vec<ShapeRef> = (0..view.index.rings.len())
        .filter(|&r| edits.own(r).is_some_and(&pick))
        .map(|r| view.index.ref_of(r))
        .collect();
    out.sort_unstable();
    out
}

/// True if at least one shape of `o` is shown: its outer ring or line is
/// not hidden, by itself or by a ring that holds it. A hole is no shape.
fn has_shown_shape(o: &Object) -> bool {
    let index = index_now(o);
    let edits = o.shapes.as_ref().map_or(&[][..], |e| &e.edits[..]);
    let edits = RingEdits::new(&index, edits);
    index.shapes.iter().any(|shape| !edits.hidden(shape.outer))
}

/// Changes the edits of object `id` with `edit`, refused with `refuse`
/// when it says no to the result, gives them to its linked copies, and
/// builds the reply: the object, the shapes `listed` and how many shapes
/// and holes are hidden themselves.
fn change_edits(
    s: &mut Session,
    id: ObjectId,
    listed: &[ShapeRef],
    edit: impl FnOnce(&mut Object),
    refuse: impl FnOnce(&Object) -> Option<String>,
) -> Result<Value, CommandError> {
    let doc = &mut s.doc_mut().document;
    let o = doc
        .get_mut(id)
        .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", id.0)))?;
    let mut trial = o.clone();
    edit(&mut trial);
    if let Some(why) = refuse(&trial) {
        return Err(CommandError::Refused(why));
    }
    o.shapes = trial.shapes;
    let hidden = o
        .shapes
        .as_ref()
        .map_or(0, |e| e.edits.iter().filter(|e| e.hidden).count());
    doc.spread_shared(id);
    Ok(json!({ "id": id.0, "shapes": listed, "hidden": hidden }))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeHideParams {
    /// The object.
    pub id: u64,
    /// The shapes and holes to hide, as object.shapes lists them. A hole or
    /// island given with the shape or hole that holds it hides once, with it.
    pub shapes: Vec<ShapeRefParam>,
}

fn run_shape_hide(s: &mut Session, p: ShapeHideParams, _: Origin) -> Result<Value, CommandError> {
    let (id, view, refs) = picked(s, p.id, &p.shapes)?;
    let name = view.name.clone();
    change_edits(
        s,
        id,
        &refs,
        |o| set_hidden(o, &refs, true),
        |o| (!has_shown_shape(o)).then(|| last_shape(&name)),
    )
}

command!(
    ShapeHide,
    id: "shape.hide",
    title: "Hide shape",
    mutates: true,
    params: ShapeHideParams,
    run: run_shape_hide,
    description: "Hides shapes or holes inside one object: a hidden shape is not cut, exported or weeded and is not in the object's box, yet it stays in the object, so shape.show or shape.reset with show brings it back. shapes lists them as object.shapes numbers them: {shape} hides a shape with its holes and the islands in them; {shape, hole} hides one hole, which fills it, and the islands in it. The object stays one object, with its settings and linked copies. One undo step; hiding a shape or hole that is hidden itself already records none, while one hidden only with the shape or hole that holds it is hidden itself then, which is a step. Linked copies (see object.copies) share their shapes and change in the same step. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths), a basic shape (see object.add_basic_shape; \"Convert to paths to move parts of a shape.\": object.text_to_paths), a picture not traced yet, an object without lines, an empty shapes list, a shape or hole that does not exist, and hiding the last shown shape (a hole is no shape; delete the object instead). Returns {id, shapes: [{shape, hole?}] (the shapes hidden; one held by another given one is left out), hidden (how many shapes and holes of the object are hidden themselves now)}.",
);

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeShowParams {
    /// The object.
    pub id: u64,
    /// The hidden shapes and holes to show, as object.shapes lists them;
    /// leave it out or empty for every hidden one.
    #[serde(default)]
    pub shapes: Vec<ShapeRefParam>,
}

fn run_shape_show(s: &mut Session, p: ShapeShowParams, _: Origin) -> Result<Value, CommandError> {
    let (id, view) = target(s, p.id)?;
    let refs = if p.shapes.is_empty() {
        with_edit(s, id, &view, |e| e.hidden)
    } else {
        checked(&view, &p.shapes)?
    };
    change_edits(s, id, &refs, |o| set_hidden(o, &refs, false), |_| None)
}

command!(
    ShapeShow,
    id: "shape.show",
    title: "Show shape",
    mutates: true,
    params: ShapeShowParams,
    run: run_shape_show,
    description: "Shows hidden shapes or holes of one object again, so they are cut again: the ones shapes lists, as object.shapes numbers them ({shape} or {shape, hole}), or with shapes left out or empty every hidden one. A shape or hole hidden with the shape or hole that holds it stays hidden until that one is shown. Its place, size and turn stay as they were. One undo step; a call that shows nothing records none. Linked copies (see object.copies) share their shapes and change in the same step. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths), a basic shape (see object.add_basic_shape; \"Convert to paths to move parts of a shape.\": object.text_to_paths), a picture not traced yet, an object without lines, and a shape or hole that does not exist. Returns {id, shapes: [{shape, hole?}] (the shapes given, or with none given the ones that were hidden), hidden (how many shapes and holes of the object are hidden themselves now)}.",
);

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeResetParams {
    /// The object.
    pub id: u64,
    /// The shapes and holes to put back, as object.shapes lists them; a
    /// shape brings its holes. Leave it out or empty for every shape.
    #[serde(default)]
    pub shapes: Vec<ShapeRefParam>,
    /// Also show them again when hidden (default false). With no shapes
    /// given this is Reset all in one step.
    #[serde(default)]
    pub show: bool,
}

fn run_shape_reset(s: &mut Session, p: ShapeResetParams, _: Origin) -> Result<Value, CommandError> {
    let (id, view) = target(s, p.id)?;
    let show = p.show;
    let (refs, listed) = if p.shapes.is_empty() {
        let changed = with_edit(s, id, &view, |e| {
            !is_identity(&e.affine) || (show && e.hidden)
        });
        (Vec::new(), changed)
    } else {
        let refs = checked(&view, &p.shapes)?;
        (refs.clone(), refs)
    };
    change_edits(s, id, &listed, |o| reset(o, &refs, show), |_| None)
}

command!(
    ShapeReset,
    id: "shape.reset",
    title: "Reset shape",
    mutates: true,
    params: ShapeResetParams,
    run: run_shape_reset,
    description: "Puts shapes or holes of one object back where, how big and how turned the picture or file has them: the ones shapes lists, as object.shapes numbers them ({shape} brings its holes back too, {shape, hole} one hole), or with shapes left out or empty every shape and hole. An island in a hole is a shape of its own and keeps its own change unless it is given too. Hidden ones stay hidden, unless show is true: then they are shown again too, so shape.reset {id, show: true} is Reset all in one step. One undo step; a call that changes nothing records none. Linked copies (see object.copies) share their shapes and change in the same step. Refused, and nothing changes, for a group id, a test pattern, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths), a basic shape (see object.add_basic_shape; \"Convert to paths to move parts of a shape.\": object.text_to_paths), a picture not traced yet, an object without lines, and a shape or hole that does not exist. Returns {id, shapes: [{shape, hole?}] (the shapes given, or with none given the ones that changed), hidden (how many shapes and holes of the object are hidden themselves now)}.",
);

// ---------------------------------------------------------------- object.break_apart

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BreakApartParams {
    /// Objects or groups to break apart; a group stands for every object
    /// in it. Empty or left out means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
}

/// The parts of `o`, or why it cannot be broken apart: the checks of
/// [`target`], then one part only or more than [`MAX_PARTS`].
fn breakable(o: &Object) -> Result<Vec<(Vec<CutPath>, Vec<usize>)>, String> {
    if o.test_pattern.is_some() {
        return Err(PATTERN.into());
    }
    if o.bridge.is_some() {
        return Err(super::bridge::NO_CUT.into());
    }
    if o.offset.is_some() {
        return Err(BREAK_OUTLINE.into());
    }
    // Made from its settings; it breaks once converted to paths.
    if o.basic_shape.is_some() {
        return Err(crate::basic_shape::CONVERT_FIRST.into());
    }
    if matches!(o.source, Source::Raster { .. }) && o.geometry.is_empty() {
        return Err(NOT_TRACED.into());
    }
    if index_now(o).rings.is_empty() {
        return Err(no_lines(&o.name));
    }
    match parts_at_most(o, MAX_PARTS) {
        Err(shapes) => Err(break_too_many(&o.name, shapes)),
        Ok(parts) if parts.len() <= 1 => Err(break_single(&o.name)),
        Ok(parts) => Ok(parts),
    }
}

/// One part, ready to become an object.
struct Part {
    /// Its number in reading order, 1-based.
    number: usize,
    /// Its paths in the original's local mm.
    paths: Vec<CutPath>,
    /// The style of each of its rings in the original, in the order its
    /// subpaths are written.
    styles: Vec<LineStyle>,
    /// Its page in the original's local mm.
    page: Rect,
    bytes: Arc<[u8]>,
    /// The import of `bytes`.
    import: memo::Svg,
}

/// An object to break, with its parts in base order.
struct Breaking {
    id: ObjectId,
    parts: Vec<Part>,
    dropped_hidden: usize,
}

/// The parts of `o` built and imported, numbered in reading order: by the
/// placed box of each part's paths (stroke not counted), its top-left
/// rounded to 0.01 mm, top first, then left.
fn plan(o: &Object, parts: Vec<(Vec<CutPath>, Vec<usize>)>) -> Result<Breaking, CommandError> {
    let placement = o.transform.affine(o.local_bounds);
    let mut out = Vec::with_capacity(parts.len());
    let mut corners = Vec::with_capacity(parts.len());
    for (paths, rings) in parts {
        let styles = rings
            .iter()
            .map(|&r| crate::line_styles::style_of_ring(o, r))
            .collect();
        let bounds = geometry::bounds(&paths).unwrap_or(Rect::ZERO);
        let page = page_of(bounds);
        let bytes: Arc<[u8]> = Arc::from(part_svg(&paths, page).into_bytes());
        let import = memo::svg(&bytes, memo::Fonts::ForDocument).map_err(|e| {
            CommandError::Failed(format!(
                "internal: a part of '{}' does not import: {e}",
                o.name
            ))
        })?;
        let placed = paths
            .iter()
            .map(|p| (placement * p.path.clone()).bounding_box())
            .reduce(|a, b| a.union(b))
            .unwrap_or(Rect::ZERO);
        let key = |v: f64| (v * 100.0).round() as i64;
        corners.push((key(placed.y0), key(placed.x0)));
        out.push(Part {
            number: 0,
            paths,
            styles,
            page,
            bytes,
            import,
        });
    }
    let mut reading: Vec<usize> = (0..out.len()).collect();
    reading.sort_by_key(|&k| corners[k]);
    for (n, k) in reading.into_iter().enumerate() {
        out[k].number = n + 1;
    }
    Ok(Breaking {
        id: o.id,
        parts: out,
        dropped_hidden: hidden_shapes(o),
    })
}

/// Gives part `o` the styles of its rings `styles` (in the order its
/// subpaths are written): one style for all of them becomes the part's
/// own, else the part takes `object` (the original's style) and each ring
/// of another style an exception by its key. When the part's rings do not
/// match `styles` one to one, it keeps `object` alone.
fn style_part(o: &mut Object, object: &LineStyle, styles: &[LineStyle]) {
    if let Some(first) = styles.first()
        && styles.iter().all(|s| s == first)
    {
        o.line_style = first.clone();
        return;
    }
    o.line_style = object.clone();
    let index = index_now(o);
    if index.rings.len() != styles.len() {
        return;
    }
    for (ring, style) in index.rings.iter().zip(styles) {
        o.line_styles
            .set(RingId::Ring(ring.key), Some(style.clone()), object);
    }
    o.line_styles.basis = StyleBasis(Some(base_now(o)));
}

/// Replaces the object `b.id` with its parts, in its place in the document
/// and in a new group named after it, where it was in the tree. Every
/// linked outline that lists it lists the parts instead. Returns the group
/// and the parts in base order.
fn break_one(doc: &mut Document, b: Breaking) -> (ObjectId, Vec<ObjectId>) {
    let orig = doc.get(b.id).expect("checked above").clone();
    let placement = orig.transform.affine(orig.local_bounds);
    let mut ids = Vec::with_capacity(b.parts.len());
    for part in b.parts {
        let name = format!("{} {}", orig.name, part.number);
        let source = Source::Svg {
            name: format!("{name}.svg"),
            bytes: part.bytes,
        };
        let id = doc.add(name, source, part.paths);
        let o = doc.get_mut(id).expect("added above");
        o.transform = orig.transform;
        o.transform.center_mm = placement * o.local_bounds.center();
        o.frame = part.page;
        o.visible = orig.visible;
        o.cut_enabled = orig.cut_enabled;
        o.cut = orig.cut;
        o.keep = orig.keep;
        o.step = orig.step;
        o.parent = orig.parent;
        // Local 0,0 at the page's top-left, then the geometry its own SVG
        // gives, so an open or a reload builds the same in the same place.
        rebase(o);
        let (import, paths) = part.import;
        let bounds = geometry::bounds(&paths).unwrap_or(Rect::ZERO);
        o.share_geometry_anchored(paths, bounds, import.page_frame_mm);
        style_part(o, &orig.line_style, &part.styles);
        ids.push(id);
    }
    let at = doc
        .objects
        .iter()
        .position(|o| o.id == b.id)
        .expect("checked above");
    let parts = doc.objects.split_off(doc.objects.len() - ids.len());
    doc.objects.splice(at..=at, parts);
    let group = doc.group(&ids, orig.name.clone());
    for o in &mut doc.objects {
        if let Some(offset) = o.offset.as_mut()
            && offset.sources.iter().any(|s| s.object == b.id)
        {
            offset.sources = std::mem::take(&mut offset.sources)
                .into_iter()
                .flat_map(|s| {
                    if s.object == b.id {
                        ids.iter().map(|&object| OffsetSource { object }).collect()
                    } else {
                        vec![s]
                    }
                })
                .collect();
        }
    }
    (group, ids)
}

fn run_break_apart(s: &mut Session, p: BreakApartParams, _: Origin) -> Result<Value, CommandError> {
    let given = resolve_ids(s, &p.ids)?;
    // The parts would take the place of a copy, also with the whole
    // group given.
    let tree = s.doc().document.tree();
    if given.iter().any(|id| tree.auto_copy_of(*id).is_some()) {
        return Err(CommandError::Refused(BREAK_IN_COPY.into()));
    }
    let mut skipped: Vec<(ObjectId, String)> = Vec::new();
    let mut planned = Vec::new();
    let mut broke_text = false;
    for id in given {
        let o = s
            .doc()
            .document
            .get(id)
            .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", id.0)))?;
        // The parts could not follow a projection, nor lines cut there.
        if crate::line_styles::family(&s.doc().document, id).len() > 1 {
            skipped.push((id, BREAK_PROJECTED.into()));
            continue;
        }
        match breakable(o) {
            Ok(parts) => {
                broke_text |= o.text.is_some();
                planned.push(plan(o, parts)?);
            }
            Err(why) => skipped.push((id, why)),
        }
    }
    if planned.is_empty() {
        let why = skipped.into_iter().next().map(|(_, why)| why);
        return Err(CommandError::Refused(why.unwrap_or_default()));
    }

    let st = s.doc_mut();
    let mut broken = Vec::with_capacity(planned.len());
    let mut selection = std::collections::BTreeSet::new();
    for b in planned {
        let (from, dropped) = (b.id, b.dropped_hidden);
        let (group, parts) = break_one(&mut st.document, b);
        selection.extend(parts.iter().copied());
        broken.push(json!({
            "from": from.0,
            "group": group.0,
            "parts": ids_json(&parts),
            "dropped_hidden": dropped,
        }));
    }
    // A linked copy left alone in its group is linked no more: the
    // session dissolves such groups after its checks (`run_mutating`).
    st.selection = selection;
    let skipped: Vec<Value> = skipped
        .into_iter()
        .map(|(id, why)| json!({ "id": id.0, "why": why }))
        .collect();
    let mut out = json!({ "broken": broken, "skipped": skipped });
    if broke_text {
        out["note"] = crate::text::BROKE_TEXT.into();
    }
    Ok(out)
}

command!(
    ObjectBreakApart,
    id: "object.break_apart",
    title: "Break apart",
    mutates: true,
    params: BreakApartParams,
    run: run_break_apart,
    description: "Splits objects into separate objects, one per shape (as object.shapes lists them), in one undo step (the window's Break apart). ids are objects or groups (a group stands for every object in it, at any depth); an empty list means the current selection. Each object breaks into its own new group named after it, which takes the object's place: in its group, if it had one, and in the drawing order. A part is a shape with its holes and keeps the line styles of its lines (see object.set_line_style): one style for all its lines becomes the part's own, else it takes the object's style and its other lines keep theirs; an island in a hole is a part of its own; outer lines of one path that cross stay one part. Shape changes are kept in the parts. Hidden shapes are left out and counted; a hidden hole stays filled. Parts are named \"<name> 1\" to \"<name> n\" in reading order on the mat (top to bottom, then left to right), sit in the group in the file's order, and keep the object's cut options, keep mode, visibility and Cut switch. They are plain shapes: no file link, no linked copies, no shape changes, and a retrace or reload no longer applies. A text (see object.text) breaks into one object per letter shape (the dot of an i is a part of its own), or, drawn as a centre line, one per line; the parts are plain shapes that cut the same lines, and the reply has note \"The text became shapes, one object per letter.\". Only the given linked copies break; the others stay linked. An outline that follows the object follows all its parts. The parts become the selection. An object that cannot be broken is left as it is and listed in skipped: a test pattern, a linked outline (detach it first), a basic shape (see object.add_basic_shape; \"Convert to paths to move parts of a shape.\": convert it with object.text_to_paths first), a picture not traced yet, an object without lines, an object with only one shape, one with more than 500 shapes, and an object with a projection or one that is a projection, as after Move lines to step (see shape.move_to_step; \"Some lines of this object are cut in another step. Move them back first, then break it apart.\"). Refused, and nothing changes, when none of them can be broken, with the first one's reason. Returns {broken: [{from (the object's id, now gone), group (the new group), parts: [id] (in the file's order), dropped_hidden (hidden shapes left out)}], skipped: [{id, why}]}, plus note when a text was broken. Breaking apart anything in an Auto-copy group (see group.auto_copy), a copy, an object of one or the whole group, is refused with \"Break apart does not work inside an Auto-copy group. Turn the group into a normal group first.\" (see group.make_plain).",
);
