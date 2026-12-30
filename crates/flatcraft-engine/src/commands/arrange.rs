//! Arrange commands: align, distribute and Arrange once (packing).

use flatcraft_core::auto_arrange::Fit;
use flatcraft_core::document::{Document, Mirror, Object, ObjectId};
use kurbo::{Rect, Vec2};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    NoParams, arrange_bounds, centred_turned_arrange_bounds, command, common_box, covered_groups,
    cutting_area, ids_json, inside, knife_of, normalize_deg, object_mut, refuse_members,
    resolve_ids, translate, unit_leaves, units_named,
};
use crate::by_shape::{self, ByShape, Near, WhyBoxes, shapes_of};
use crate::earlier::around::{self, Around, Named};
use crate::mirror::{MirrorFacts, cut_flip};
use crate::offset::links::{joined, outline_sources, redirect};
use crate::placement;
use crate::report::Report;
use crate::session::{CommandError, Origin, Session};

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignMode {
    Left,
    Hcenter,
    Right,
    Top,
    Vcenter,
    Bottom,
}

#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AlignTarget {
    /// The common bounding box of the given objects.
    #[default]
    Selection,
    /// The cutting area (the mat's grid, minus a safety margin while the mat is not calibrated).
    CuttingArea,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AlignParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Which edge or centre line to line up.
    pub mode: AlignMode,
    /// What to align to (default selection).
    #[serde(default)]
    pub relative_to: AlignTarget,
}

fn run_align(s: &mut Session, p: AlignParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &s.doc().document;
    let units = units_named(doc, &p.ids, &ids);
    refuse_members(doc, &units)?;
    let mw = knife_of(s);
    let target = match p.relative_to {
        AlignTarget::CuttingArea => super::used_area(s)?,
        AlignTarget::Selection => common_box(&s.doc().document, &units, mw).unwrap_or(Rect::ZERO),
    };
    // A whole group lines up as one box; its members keep their places.
    // An outline and its sources line up by their shown box and move
    // through the sources.
    let doc = &mut s.doc_mut().document;
    for list in joined(doc, &units) {
        let b = common_box(doc, &list, mw).unwrap_or(Rect::ZERO);
        let leaves: Vec<ObjectId> = list.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
        let d = match p.mode {
            AlignMode::Left => Vec2::new(target.x0 - b.x0, 0.0),
            AlignMode::Hcenter => Vec2::new(target.center().x - b.center().x, 0.0),
            AlignMode::Right => Vec2::new(target.x1 - b.x1, 0.0),
            AlignMode::Top => Vec2::new(0.0, target.y0 - b.y0),
            AlignMode::Vcenter => Vec2::new(0.0, target.center().y - b.center().y),
            AlignMode::Bottom => Vec2::new(0.0, target.y1 - b.y1),
        };
        for id in redirect(doc, &leaves) {
            translate(object_mut(doc, id)?, d);
        }
    }
    Ok(json!({ "ids": ids_json(&ids) }))
}

command!(
    ArrangeAlign,
    id: "arrange.align",
    title: "Align",
    mutates: true,
    params: AlignParams,
    run: run_align,
    description: "Aligns the bounding boxes of objects; a whole group lines up as one box and its members keep their places in it. mode: left, hcenter, right, top, vcenter or bottom. relative_to: selection (the common bounding box of the objects, default) or cutting_area (the mat's grid, minus a 5 mm safety margin while the mat is not calibrated; left puts objects at the left edge of that area). Origin the 0,0 of the grid printed on the mat, y down, units mm. A linked outline (see object.offset) and its sources line up as one box, the outline's as shown; given only the outline, its sources move and it follows them. An empty ids list means the current selection. A whole Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy) counts by its frame, and its objects keep their places in it. An object inside an Auto-arrange group or an Auto-copy group (see group.auto_copy) cannot be aligned on its own: refused with \"The Auto-arrange group places this object. Move the group, or take the object out of it.\" (in an Auto-copy group: \"The Auto-copy group places its copies. Move the whole group, or take a copy other than the original out of it.\") Returns {ids}.",
);

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DistributeAxis {
    /// Left to right, along x.
    Horizontal,
    /// Top to bottom, along y (down).
    Vertical,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DistributeParams {
    /// Object ids, at least 3; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// The direction to spread the objects in.
    pub axis: DistributeAxis,
}

/// The start and end of `r` on `axis`.
fn span(r: Rect, axis: DistributeAxis) -> (f64, f64) {
    match axis {
        DistributeAxis::Horizontal => (r.x0, r.x1),
        DistributeAxis::Vertical => (r.y0, r.y1),
    }
}

fn run_distribute(s: &mut Session, p: DistributeParams, _: Origin) -> Result<Value, CommandError> {
    let from_selection = p.ids.is_empty();
    let leaves = resolve_ids(s, &p.ids)?;
    // A whole group is one item with its common box, and so is an
    // outline with its sources.
    let units = units_named(&s.doc().document, &p.ids, &leaves);
    refuse_members(&s.doc().document, &units)?;
    let entries = joined(&s.doc().document, &units);
    if entries.len() < 3 {
        let have = if from_selection {
            format!("{} are selected", entries.len())
        } else {
            format!("got {}", entries.len())
        };
        // Say why when an outline and its original made two ids one.
        let joined = if entries.len() < units.len() {
            " An outline and its original count as one."
        } else {
            ""
        };
        return Err(CommandError::InvalidParams(format!(
            "Distribute needs at least 3 objects, {have}.{joined}"
        )));
    }
    let mw = knife_of(s);
    let doc = &s.doc().document;
    // Each entry by its first object's unit, with what moves.
    let mut items: Vec<(ObjectId, Vec<ObjectId>, f64, f64)> = Vec::with_capacity(entries.len());
    for entry in &entries {
        let b = common_box(doc, entry, mw)
            .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", entry[0].0)))?;
        let (lo, hi) = span(b, p.axis);
        let objects: Vec<ObjectId> = entry.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
        items.push((entry[0], redirect(doc, &objects), lo, hi));
    }
    // Stable: equal centres keep the given order.
    items.sort_by(|a, b| (a.2 + a.3).total_cmp(&(b.2 + b.3)));
    let n = items.len();
    let (start, end) = (items[0].2, items[n - 1].3);
    let total: f64 = items.iter().map(|(_, _, lo, hi)| hi - lo).sum();
    let gap = (end - start - total) / (n - 1) as f64;
    let doc = &mut s.doc_mut().document;
    // Each start from the fixed first object, never from the previous
    // move, so rounding does not add up. The ends do not move at all.
    let mut before = 0.0;
    for (k, (_, moved, lo, hi)) in items.iter().enumerate() {
        if k > 0 && k < n - 1 {
            let target = start + before + k as f64 * gap;
            let d = target - lo;
            let d = match p.axis {
                DistributeAxis::Horizontal => Vec2::new(d, 0.0),
                DistributeAxis::Vertical => Vec2::new(0.0, d),
            };
            for leaf in moved {
                translate(object_mut(doc, *leaf)?, d);
            }
        }
        before += hi - lo;
    }
    let order: Vec<ObjectId> = items.iter().map(|(id, _, _, _)| *id).collect();
    Ok(json!({ "ids": ids_json(&order), "gap_mm": gap }))
}

command!(
    ArrangeDistribute,
    id: "arrange.distribute",
    title: "Distribute",
    mutates: true,
    params: DistributeParams,
    run: run_distribute,
    description: "Spreads 3 or more objects (a whole group counts as one, with its common box) so the gaps between neighbouring bounding boxes are equal. axis: horizontal (left to right, along x) or vertical (top to bottom, along y down). The objects are ordered by the centre of their bounding box on that axis; equal centres keep the order of ids (for the selection, that is id order). The first and the last object stay where they are, the others move only along the axis. If the objects together are longer than the span, the gaps are negative and they overlap evenly. Units mm, origin the 0,0 of the grid printed on the mat. A linked outline (see object.offset) and its sources count as one object with the outline's box; given only the outline, its sources move and it follows them. An empty ids list means the current selection. A whole Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy) counts by its frame, and its objects keep their places in it. An object inside an Auto-arrange group or an Auto-copy group (see group.auto_copy) cannot be distributed on its own: refused with \"The Auto-arrange group places this object. Move the group, or take the object out of it.\" (in an Auto-copy group: \"The Auto-copy group places its copies. Move the whole group, or take a copy other than the original out of it.\") Refuses fewer than 3 objects. Returns {ids (in the new order), gap_mm}.",
);

/// Moves `o` by `d` if it then lies inside `area`. Otherwise it stays
/// exactly where it was and the result is false.
fn place(o: &mut Object, d: Vec2, area: Rect, mw: crate::cutgeom::Knife) -> bool {
    let centre = o.transform.center_mm;
    translate(o, d);
    if arrange_bounds(o, mw).is_some_and(|nb| inside(nb, area)) {
        return true;
    }
    // Put the saved centre back: moving back by -d can leave float noise.
    o.transform.center_mm = centre;
    false
}

/// What moves when the Arrange once item `leaves` moves: the objects
/// with every linked outline replaced by its sources ([`redirect`]), then
/// the outlines themselves, carried along so their box counts for the fit
/// (the follow pass sets their place again after the command).
pub(crate) fn moving(
    doc: &flatcraft_core::document::Document,
    leaves: &[ObjectId],
) -> Vec<ObjectId> {
    let mut out = redirect(doc, leaves);
    for id in leaves {
        if !out.contains(id) {
            out.push(*id);
        }
    }
    out
}

/// [`place`] for a unit: the item `unit` with the objects `leaves` (a
/// whole group, or an outline and its sources) moves by `d` if its box
/// then lies inside `area` (every shown object's box), else every object
/// stays exactly where it was.
fn place_unit(
    doc: &mut flatcraft_core::document::Document,
    unit: ObjectId,
    leaves: &[ObjectId],
    d: Vec2,
    area: Rect,
    mw: crate::cutgeom::Knife,
) -> Result<bool, CommandError> {
    if leaves == [unit] && !crate::offset::links::linked(doc, unit) {
        return Ok(place(object_mut(doc, unit)?, d, area, mw));
    }
    let leaves = moving(doc, leaves);
    // An Auto-arrange group counts by its frame (its members, and the ones
    // that do not fit, are not checked): the frame moves with them.
    let framed = framed(doc, &leaves);
    // A group whose objects are all hidden takes no place (as
    // `placement::auto_units` counts it).
    let shown = |f: &Rect| {
        framed
            .iter()
            .any(|(id, g)| g == f && doc.get(*id).is_some_and(|o| o.visible))
    };
    let mut fits = framed
        .values()
        .filter(|f| shown(f))
        .all(|f| inside(*f + d, area));
    let saved: Vec<kurbo::Point> = leaves
        .iter()
        .filter_map(|id| doc.get(*id))
        .map(|o| o.transform.center_mm)
        .collect();
    for id in &leaves {
        let o = object_mut(doc, *id)?;
        translate(o, d);
        // A bridge moves with its unit but takes no room of its own.
        if o.visible
            && o.bridge.is_none()
            && !framed.contains_key(id)
            && arrange_bounds(o, mw).is_some_and(|nb| !inside(nb, area))
        {
            fits = false;
        }
    }
    if !fits {
        for (id, c) in leaves.iter().zip(saved) {
            object_mut(doc, *id)?.transform.center_mm = c;
        }
    }
    Ok(fits)
}

/// The objects of `leaves` that lie in an Auto-arrange group, each with
/// its group's frame.
fn framed(
    doc: &flatcraft_core::document::Document,
    leaves: &[ObjectId],
) -> std::collections::BTreeMap<ObjectId, Rect> {
    let mut out = std::collections::BTreeMap::new();
    if !crate::auto_group::pass::has_auto(doc) {
        return out;
    }
    let tree = doc.tree();
    for id in leaves {
        if let Some(f) = frame_of(&tree, *id) {
            out.insert(*id, f.1);
        }
    }
    out
}

/// The Auto-arrange group object `id` lies in (at any depth) and its frame,
/// `None` for an object in none: what `placement::AutoObject::frame` holds.
pub fn frame_of(tree: &flatcraft_core::nodes::Tree, id: ObjectId) -> Option<(ObjectId, Rect)> {
    let g = tree.auto_of(id)?;
    let a = tree.group(g)?.auto_arrange.as_ref()?;
    Some((g, a.frame))
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutoParams {
    /// The objects to pack; empty means the current selection, and with
    /// nothing selected every visible object.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Gap between objects in mm, 0 to 100. Without it: the distance set in Settings.
    #[schemars(range(min = 0, max = 100))]
    pub spacing_mm: Option<f64>,
    /// Lets objects turn by 90 degrees clockwise when that packs them
    /// better (default false). Leave it off for material with a direction.
    #[serde(default)]
    pub allow_turning: bool,
    /// boxes (default) packs by the bounding boxes. shapes also packs by the real outlines, so a piece may reach into the bay of another one, and keeps the better result of the two. It can take some seconds.
    #[serde(default)]
    pub fit: FitParam,
    /// The earlier jobs to go around in this call, by their ids (see earlier.get): in place of those the person ticked, and also while the person has earlier cuts switched off. An empty list goes around none. The check before the cut still goes by what the person ticked. Default: what the person ticked.
    #[serde(default)]
    pub around: Option<Vec<String>>,
}

/// What `arrange.auto` and an Auto-arrange group pack by ([`Fit`]). Serialize
/// gives the schema its default.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum FitParam {
    /// The bounding boxes.
    #[default]
    Boxes,
    /// The real outlines, where that is better than the boxes.
    Shapes,
}

impl From<FitParam> for Fit {
    fn from(p: FitParam) -> Self {
        match p {
            FitParam::Boxes => Fit::Boxes,
            FitParam::Shapes => Fit::Shapes,
        }
    }
}

/// The id of Arrange once.
pub(crate) const AUTO: &str = "arrange.auto";

/// Whether the call `id` with `params` packs by shape, which may take seconds.
pub(crate) fn is_by_shape(id: &str, params: &Value) -> bool {
    id == AUTO && params.get("fit").and_then(Value::as_str) == Some(Fit::Shapes.key())
}

/// Why nothing moved after a stop.
pub const STOPPED: &str = "Stopped. Nothing was moved.";

/// What a turn and a move of a unit change, to put back exactly when the
/// unit does not fit after all: each object's transform and each group's
/// own angle.
struct Saved {
    objects: Vec<(ObjectId, flatcraft_core::transform::Transform)>,
    groups: Vec<(ObjectId, f64)>,
}

impl Saved {
    /// What a turn and a move of the item with the objects `leaves`
    /// change.
    fn of(doc: &flatcraft_core::document::Document, leaves: &[ObjectId]) -> Self {
        let leaves = moving(doc, leaves);
        Self {
            objects: leaves
                .iter()
                .filter_map(|id| doc.get(*id).map(|o| (*id, o.transform)))
                .collect(),
            // Only the groups the turn changes.
            groups: covered_groups(doc, &leaves)
                .into_iter()
                .filter_map(|g| doc.group_node(g).map(|n| (g, n.rotation_deg)))
                .collect(),
        }
    }

    fn restore(self, doc: &mut flatcraft_core::document::Document) -> Result<(), CommandError> {
        for (id, t) in self.objects {
            object_mut(doc, id)?.transform = t;
        }
        for (id, deg) in self.groups {
            if let Some(g) = doc.group_node_mut(id) {
                g.rotation_deg = deg;
            }
        }
        Ok(())
    }
}

/// Turns the item with the objects `leaves` by `deg` about `centre`, the
/// centre of its box, as `object.rotate` turns one unit: every object's
/// centre turns about it and its rotation grows by the angle, and the own
/// angle of every group it covers with it, except the groups in
/// `keep_angle_of` and every Auto-arrange group (its angle stays 0). An
/// outline turns through its sources.
pub(crate) fn turn_unit(
    doc: &mut flatcraft_core::document::Document,
    leaves: &[ObjectId],
    centre: kurbo::Point,
    deg: f64,
    keep_angle_of: &[ObjectId],
) -> Result<(), CommandError> {
    let leaves = moving(doc, leaves);
    let members: Vec<kurbo::Point> = leaves
        .iter()
        .filter_map(|id| doc.get(*id))
        .map(|o| o.transform.center_mm)
        .collect();
    let moved = placement::auto_turn(centre, &members, deg);
    for (id, c) in leaves.iter().zip(moved) {
        let t = &mut object_mut(doc, *id)?.transform;
        t.center_mm = c;
        t.rotation_deg = normalize_deg(t.rotation_deg + deg);
    }
    for g in covered_groups(doc, &leaves) {
        if keep_angle_of.contains(&g) || doc.group_node(g).is_some_and(|n| n.auto_arrange.is_some())
        {
            continue;
        }
        if let Some(n) = doc.group_node_mut(g) {
            n.rotation_deg = normalize_deg(n.rotation_deg + deg);
        }
    }
    Ok(())
}

/// Takes the float noise of turns there and back out of the angles of what
/// [`turn_unit`] turns for `leaves`, so an angle a person can type comes back
/// exactly.
pub(crate) fn tidy_angles(doc: &mut Document, leaves: &[ObjectId], keep_angle_of: &[ObjectId]) {
    let tidy = |deg: f64| normalize_deg((deg * 1e12).round() / 1e12);
    let leaves = moving(doc, leaves);
    for id in &leaves {
        if let Some(o) = doc.get_mut(*id) {
            o.transform.rotation_deg = tidy(o.transform.rotation_deg);
        }
    }
    for g in covered_groups(doc, &leaves) {
        if let Some(n) = doc
            .group_node_mut(g)
            .filter(|_| !keep_angle_of.contains(&g))
            && n.auto_arrange.is_none()
        {
            n.rotation_deg = tidy(n.rotation_deg);
        }
    }
}

/// The true box of `o` on the mat after Arrange once turns it about the
/// centre of its box ([`placement::turned_box`]), `None` without a box.
pub(crate) fn turned_arrange_bounds(o: &Object, mw: crate::cutgeom::Knife) -> Option<Rect> {
    let b = arrange_bounds(o, mw)?;
    let centred = centred_turned_arrange_bounds(o, mw)?;
    Some(placement::turned_box(b, o.transform.center_mm, centred))
}

/// Adds to an answer which way won, and by how much.
pub(crate) fn say_fit(
    out: &mut Value,
    (used, why): (Fit, Option<WhyBoxes>),
    shorter_mm: f64,
    more: usize,
) {
    out["fit_used"] = used.key().into();
    out["shorter_mm"] = shorter_mm.into();
    out["more_placed"] = more.into();
    if let Some(why) = why {
        out["why_boxes"] = why.said().into();
    }
}

/// What [`apply`] did.
struct Applied {
    placed: Vec<ObjectId>,
    turned: Vec<ObjectId>,
    did_not_fit: Vec<ObjectId>,
}

/// Turns and moves the items of `plan`, each with its objects `members`.
fn apply(
    doc: &mut Document,
    plan: &placement::AutoPlan<ObjectId>,
    members: &impl Fn(ObjectId) -> Vec<ObjectId>,
    area: Rect,
    mw: crate::cutgeom::Knife,
) -> Result<Applied, CommandError> {
    let mut done = Applied {
        placed: Vec::new(),
        turned: Vec::new(),
        did_not_fit: plan.did_not_fit.clone(),
    };
    for &(id, d) in &plan.moves {
        let objects = members(id);
        let Some((centre, deg)) = plan.turn_of(&id) else {
            // Never report an object as placed unless it really is inside.
            if place_unit(doc, id, &objects, d, area, mw)? {
                done.placed.push(id);
            } else {
                done.did_not_fit.push(id);
            }
            continue;
        };
        // The turn, then the move, in this one undo step; when the unit is
        // not inside after all, both are taken back exactly.
        let saved = Saved::of(doc, &objects);
        turn_unit(doc, &objects, centre, deg, &[])?;
        if place_unit(doc, id, &objects, d, area, mw)? {
            done.placed.push(id);
            done.turned.push(id);
        } else {
            saved.restore(doc)?;
            done.did_not_fit.push(id);
        }
    }
    Ok(done)
}

fn run_auto(s: &mut Session, p: AutoParams, _: Origin) -> Result<Value, CommandError> {
    // The range of spacing_mm is the schema's (checked by the registry).
    // JSON has no NaN or infinity; this guards a caller that builds the
    // params in code.
    let spacing_mm = p.spacing_mm.unwrap_or(s.prefs.object_distance());
    if !spacing_mm.is_finite() {
        return Err(CommandError::InvalidParams(
            "spacing_mm must be a number".into(),
        ));
    }
    let area = cutting_area(s)?;
    // Empty: the selection, and with nothing selected every visible object.
    let chosen = if p.ids.is_empty() {
        s.doc().selection.iter().copied().collect()
    } else {
        resolve_ids(s, &p.ids)?
    };
    let mw = knife_of(s);
    let earlier = Named::or_ticked(p.around.as_deref(), s, s.doc())?;
    let as_one = !earlier.is_idle() && around::flips_as_one(s, &s.doc().document);
    let facts = MirrorFacts::from_session(&s.doc().document, s);
    let (outlines, pace) = (s.outlines.clone(), s.pace.clone());
    let stop = move || pace.as_ref().is_some_and(|p| p.is_stopped());
    let doc = &mut s.doc_mut().document;
    // A whole group packs as one item, a member picked inside a group
    // alone (see `placement::auto_keys` and `placement::auto_units`).
    // An outline packs with its sources, by its box (see
    // `placement::join_outlines`).
    let order: Vec<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
    let tree = doc.tree();
    // Chosen by ids: a lone member's id is that member, not its group.
    // A bridge is never packed: it moves with the shapes it holds (the
    // follow pass), or with its group.
    let named = units_named(doc, &p.ids, &chosen);
    let units: Vec<ObjectId> = named
        .iter()
        .copied()
        .filter(|u| doc.get(*u).is_none_or(|o| o.bridge.is_none()))
        .collect();
    // Only bridges chosen: nothing to pack (no units means every object).
    if units.is_empty() && !named.is_empty() {
        let mut out = json!({
            "placed": [],
            "did_not_fit": [],
            "fixed": [],
            "hidden": [],
            "turned": [],
        });
        if p.fit == FitParam::Shapes {
            say_fit(&mut out, (Fit::Boxes, Some(WhyBoxes::NotBetter)), 0.0, 0);
        }
        return Ok(out);
    }
    let (mut keys, mut chosen_units) = placement::auto_keys_of(&tree, &order, units);
    // A member of an Auto-arrange group stays where its group puts it.
    refuse_members(doc, &chosen_units)?;
    placement::join_outlines(&mut keys, &mut chosen_units, &order, &outline_sources(doc));
    let members = |unit: ObjectId| -> Vec<ObjectId> {
        order
            .iter()
            .zip(&keys)
            .filter(|(_, k)| **k == unit)
            .map(|(l, _)| *l)
            .collect()
    };
    // Bridges are neither packed nor obstacles, and never widen the box
    // of a group they are in.
    let leaves: Vec<(ObjectId, placement::AutoObject<ObjectId>)> = doc
        .objects
        .iter()
        .zip(keys.iter().copied())
        .filter(|(o, _)| o.bridge.is_none())
        .map(|(o, key)| {
            let item = placement::AutoObject {
                key: o.id,
                visible: o.visible,
                // An untraced picture by its image; nothing at all (an
                // empty object without a frame) cannot be placed.
                bounds: arrange_bounds(o, mw),
                // A test pattern is always cut the right way round.
                may_turn: o.test_pattern.is_none(),
                // The true turned box, only when turning is allowed.
                turned_bounds: if p.allow_turning {
                    turned_arrange_bounds(o, mw)
                } else {
                    None
                },
                // An Auto-arrange group packs by its frame.
                frame: frame_of(&tree, o.id),
            };
            (key, item)
        })
        .collect();
    let objects = placement::auto_units(&leaves);
    let of_units: Vec<(ObjectId, ObjectId)> = leaves.iter().map(|(u, o)| (*u, o.key)).collect();
    let cuts = earlier.for_units(doc, &of_units, as_one);
    let sheet = (area, spacing_mm);
    let turning = p.allow_turning;
    let plan_by = |by_shape: Option<&ByShape<ObjectId>>| {
        placement::auto_arrange_by(&objects, &chosen_units, sheet, turning, &cuts, by_shape)
    };
    let mut plan = match p.fit {
        FitParam::Boxes => plan_by(None),
        FitParam::Shapes => {
            // An open question may be answered with each group in place.
            let open = facts.asks().then(|| MirrorFacts {
                choice: Some(Mirror::EachGroup),
                ..facts.clone()
            });
            let flip = cut_flip(doc, open.as_ref().unwrap_or(&facts), mw);
            let with = (&outlines, mw);
            plan_by(Some(&ByShape {
                shapes: shapes_of(doc, &leaves, &objects, turning, flip.as_ref(), with),
                work: by_shape::ONCE,
                stop: &stop,
            }))
        }
    };
    if plan.why_boxes == Some(WhyBoxes::Stopped) {
        return Err(CommandError::Refused(STOPPED.into()));
    }
    let as_it_was = (plan.fit_used == Fit::Shapes).then(|| doc.clone());
    let mut done = apply(doc, &plan, &members, area, mw)?;
    if let Some(as_it_was) = as_it_was {
        // The boxes are the measure here too: what By shape cannot keep, or
        // what the check before a cut would say of it alone, is not taken.
        let near = |doc: &Document| match earlier.is_idle() {
            true => Near::default(),
            false => Near::of(&earlier.found(doc, &facts, (&outlines, mw))),
        };
        let missing = done.did_not_fit.len() > plan.did_not_fit.len();
        let too_near = near(doc);
        if missing || too_near.any() {
            let by_shape = std::mem::replace(doc, as_it_was);
            let boxes = plan_by(None);
            let by_boxes = apply(doc, &boxes, &members, area, mw)?;
            let worse = too_near.worse_than(near(doc));
            if missing || worse.is_some() {
                let why = worse.filter(|_| !missing).unwrap_or(WhyBoxes::NotBetter);
                plan = placement::AutoPlan {
                    why_boxes: Some(why),
                    ..boxes
                };
                done = by_boxes;
            } else {
                *doc = by_shape;
            }
        }
    }
    let Applied {
        placed,
        turned,
        did_not_fit,
    } = done;
    let mut out = json!({
        "placed": ids_json(&placed),
        "did_not_fit": ids_json(&did_not_fit),
        "fixed": ids_json(&plan.fixed),
        "hidden": ids_json(&plan.hidden),
        "turned": ids_json(&turned),
    });
    if as_one && !did_not_fit.is_empty() {
        out["why"] = around::AS_ONE.into();
    }
    if p.fit == FitParam::Shapes {
        let fit = (plan.fit_used, plan.why_boxes);
        say_fit(&mut out, fit, plan.shorter_mm, plan.more);
    }
    Ok(out)
}

command!(
    ArrangeAuto,
    id: "arrange.auto",
    title: "Arrange once",
    mutates: true,
    params: AutoParams,
    run: run_auto,
    description: "Packs objects into the cutting area once, keeping size, in one undo step (the window's Arrange once; for a group that stays arranged, see group.auto_arrange). ids are the objects to pack; an empty list means the current selection, and with nothing selected every visible object. Hidden objects are never packed and never obstacles; neither are bridges (see object.add_bridge), which move with the shapes they hold; hidden objects among the ones to pack stay where they are and are listed in hidden. A picture that is not traced yet counts by its image. A whole group packs as one item with the common box of its visible members, and its members keep their places in it; the group's id is listed in the results. An Auto-arrange or Auto-copy group packs by its frame, and its members move with the frame; an item that holds one never turns. An object inside an Auto-arrange group or an Auto-copy group (see group.auto_copy) cannot be chosen on its own: refused with \"The Auto-arrange group places this object. Move the group, or take the object out of it.\" (in an Auto-copy group: \"The Auto-copy group places its copies. Move the whole group, or take a copy other than the original out of it.\") Members picked inside a group (some, not all of it) pack on their own, and the rest of their group stays where it is as one obstacle. Groups that are not chosen are obstacles as a whole. Every other visible object stays exactly where it is and is an obstacle: the packed objects fit around it, spacing_mm (without it: the distance set in Settings) away from it, and never overlap it. Packing works on bounding boxes (see fit for the real shapes): it tries a few orders (tallest, widest, largest and longest first; equal ones in id order) and keeps the one that places the most objects, then ends highest, then narrowest. Each object goes to the free spot nearest the top of the cutting area, then nearest its left, with spacing_mm between packed objects. Rotation stays as it is unless allow_turning is true (default false): then an object may also turn by 90 degrees clockwise about the centre of its box (a whole group turns as one piece, its members with it, as object.rotate does), and it turns only when it fits only turned, or when its turned spot is strictly nearer the top, or as high and strictly nearer the left. Leave allow_turning off for material with a direction (wood grain, glitter, brushed metal, patterned or printed vinyl). With fit shapes (default boxes) I also pack by the real outlines, where a piece may reach into the bay of another one but never into its hole, and with allow_turning at 90, 180 and 270 degrees; the result counts only when it places more objects than by boxes, or as many on less length, else it is the one by boxes. Use it when material is short or the shapes are far from rectangles; it can take some seconds. The reply then also has fit_used (\"shapes\" or \"boxes\"), shorter_mm (how much shorter than by boxes, when as many are placed), more_placed (how many more objects than by boxes) and, when it is by boxes, why_boxes. The turn and the move are part of the one undo step. The same input always gives the same result. Objects that do not fit, or have nothing to place at all, keep their position and rotation and are listed in did_not_fit; they may overlap other objects. A linked outline (see object.offset) packs with its sources as one item, by the outline's box, whichever of them is chosen; its sources move and it follows them, and the item is listed by the outline's id (or its group's). The whole top-level group of the outline, and of each of its sources, joins that item, so a group never splits. Origin the 0,0 of the grid printed on the mat, y down, units mm. When the person switched earlier cuts on for the machine and ticked jobs, the objects also keep the distance set there from what those jobs cut on the same sheet, and the reply has earlier_cuts: {distance_mm, too_near: [ids], missing: [a ticked job whose place is not known, with the reason], warnings: [text]}; tell the person every warning. With around the objects go around the jobs you name in it instead, for this call only: nothing the person set or ticked changes, and the reply has around: {distance_mm, jobs: [{id, name}] (what it went around), too_near: [ids] (what still lies on one of them or too near), warnings: [text]}. A job of another machine, mat or material is refused with the reason, and an unknown id with the ids that can be named (see earlier.get). The check before the cut still goes by what the person ticked, so tell the person to tick these jobs in the window. With Mirror set to Whole layout the pieces change sides when they are cut, so next to earlier cuts all of them are placed together where none is, or nothing moves and why says so. Returns {placed: [id], did_not_fit: [id], fixed: [id] (the obstacles), hidden: [id], turned: [id] (the placed ones that turned)}, with fit shapes also fit_used, shorter_mm, more_placed and why_boxes.",
);

/// Why Place beside the design cannot move the objects.
pub const NO_ROOM: &str =
    "There is no free spot big enough on the cutting area. Make room, or pick a bigger mat.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceBesideParams {
    /// The objects to move as one block; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Gap in mm the block keeps from every other object, 0 to 100. Without it: the distance set in Settings.
    #[schemars(range(min = 0, max = 100))]
    pub spacing_mm: Option<f64>,
    /// The earlier jobs to go around in this call, by their ids (see earlier.get): in place of those the person ticked, and also while the person has earlier cuts switched off. An empty list goes around none. The check before the cut still goes by what the person ticked. Default: what the person ticked.
    #[serde(default)]
    pub around: Option<Vec<String>>,
}

/// [`placement::Beside`] of the objects `leaves` of the document: they
/// move, with the linked outlines that follow them.
pub(crate) fn beside_of(
    doc: &flatcraft_core::document::Document,
    leaves: &[ObjectId],
    mw: crate::cutgeom::Knife,
) -> placement::Beside {
    let mut moving = moving(doc, leaves);
    // An outline whose sources all move follows them.
    for (outline, sources) in outline_sources(doc) {
        if !moving.contains(&outline)
            && !sources.is_empty()
            && sources.iter().all(|s| moving.contains(s))
        {
            moving.push(outline);
        }
    }
    let objects: Vec<placement::BesideObject> = doc
        .objects
        .iter()
        .map(|o| (o.id, o.visible, arrange_bounds(o, mw)))
        .collect();
    placement::beside_boxes(&doc.tree(), &objects, &moving)
}

/// Why Place beside the design has nothing to move.
pub const NOTHING_TO_PLACE: &str = "There is nothing to place: these objects are hidden or have no shapes. Show them first, or pick others.";

/// What [`place_beside`] did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Placed {
    /// The block moved by this (zero when it was clear already).
    Moved(Vec2),
    /// No free spot is big enough; nothing moved.
    NoRoom,
    /// Nothing of it has a box (all hidden, or no shapes); nothing moved.
    Nothing,
}

/// Moves the objects `leaves` as one block to the nearest free spot of
/// the cutting area, `spacing` mm from every other object and clear of the
/// earlier cuts of `earlier` on their sheets.
pub(crate) fn place_beside(
    s: &mut Session,
    leaves: &[ObjectId],
    spacing: f64,
    earlier: &Around,
) -> Result<Placed, CommandError> {
    let area = cutting_area(s)?;
    let mw = knife_of(s);
    let as_one = !earlier.is_idle() && around::flips_as_one(s, &s.doc().document);
    let doc = &mut s.doc_mut().document;
    let mut beside = match earlier.is_idle() {
        true => beside_of(doc, leaves, mw),
        // A bridge follows the objects it holds: it is not in their way.
        false => {
            let moving = moving(doc, leaves);
            let held = |o: &&flatcraft_core::document::Object| {
                let hosts = o.bridge.as_ref().map_or(&[][..], |b| &b.hosts);
                !hosts.is_empty() && hosts.iter().all(|h| moving.contains(h))
            };
            let bridges = doc.objects.iter().filter(held).map(|o| o.id);
            let with: Vec<ObjectId> = leaves.iter().copied().chain(bridges).collect();
            beside_of(doc, &with, mw)
        }
    };
    beside.earlier = earlier.boxes_for(doc, leaves);
    beside.earlier_mm = earlier.room_mm();
    beside.as_one = as_one;
    if beside.block().is_none() {
        return Ok(Placed::Nothing);
    }
    let Some(d) = beside.shift(area, spacing) else {
        return Ok(Placed::NoRoom);
    };
    if d != Vec2::ZERO {
        // Through the sources: a linked outline follows them, and an
        // Auto-arrange group's frame follows its objects.
        for id in redirect(doc, leaves) {
            translate(object_mut(doc, id)?, d);
        }
    }
    Ok(Placed::Moved(d))
}

fn run_place_beside(
    s: &mut Session,
    p: PlaceBesideParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let spacing_mm = p.spacing_mm.unwrap_or(s.prefs.object_distance());
    if !spacing_mm.is_finite() {
        return Err(CommandError::InvalidParams(
            "spacing_mm must be a number".into(),
        ));
    }
    let ids = resolve_ids(s, &p.ids)?;
    let earlier = Named::or_ticked(p.around.as_deref(), s, s.doc())?;
    let doc = &s.doc().document;
    let units = units_named(doc, &p.ids, &ids);
    refuse_members(doc, &units)?;
    let leaves: Vec<ObjectId> = units.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
    let d = match place_beside(s, &leaves, spacing_mm, &earlier)? {
        Placed::Moved(d) => d,
        Placed::NoRoom => return Err(CommandError::Refused(NO_ROOM.into())),
        Placed::Nothing => return Err(CommandError::Refused(NOTHING_TO_PLACE.into())),
    };
    Ok(json!({ "ids": ids_json(&ids), "moved_by_mm": [d.x, d.y] }))
}

command!(
    ObjectPlaceBeside,
    id: "object.place_beside",
    title: "Place beside the design",
    mutates: true,
    params: PlaceBesideParams,
    run: run_place_beside,
    description: "Moves objects as one block, keeping size and rotation, to the free spot of the cutting area nearest to where they are, in one undo step: the block keeps spacing_mm (without it: the distance set in Settings) from every other visible object (members of Auto-arrange and Auto-copy groups included) and from the frame of every Auto-arrange or Auto-copy group that keeps clear of other objects (around_others, see group.auto_arrange and group.auto_copy). Use it after an import that landed on the design. A block that already lies inside the cutting area and at least spacing_mm from everything stays where it is. Works on bounding boxes (as arrange.auto sees them); the spot is looked for on a 1 mm grid, the nearest top-left corner to the block's top-left (ties: nearer the top, then nearer the left). A whole group moves with the block and keeps its places; a whole Auto-arrange or Auto-copy group counts by its frame. A linked outline (see object.offset) moves with its sources. Hidden objects in the list move with the block but do not count in its box; when nothing in the list has a box (all hidden, or no shapes), the call is refused with \"There is nothing to place: these objects are hidden or have no shapes. Show them first, or pick others.\" An object inside an Auto-arrange group or an Auto-copy group (see group.auto_copy) cannot be moved on its own: refused with \"The Auto-arrange group places this object. Move the group, or take the object out of it.\" (in an Auto-copy group: \"The Auto-copy group places its copies. Move the whole group, or take a copy other than the original out of it.\") Without room, nothing moves and the call is refused with \"There is no free spot big enough on the cutting area. Make room, or pick a bigger mat.\" An empty ids list means the current selection. Origin the 0,0 of the grid printed on the mat, y down, units mm. When the person switched earlier cuts on for the machine and ticked jobs, the objects also keep the distance set there from what those jobs cut on the same sheet, and the reply has earlier_cuts: {distance_mm, too_near: [ids], missing: [a ticked job whose place is not known, with the reason], warnings: [text]}; tell the person every warning. With around the objects go around the jobs you name in it instead, for this call only: nothing the person set or ticked changes, and the reply has around: {distance_mm, jobs: [{id, name}] (what it went around), too_near: [ids] (what still lies on one of them or too near), warnings: [text]}. A job of another machine, mat or material is refused with the reason, and an unknown id with the ids that can be named (see earlier.get). The check before the cut still goes by what the person ticked, so tell the person to tick these jobs in the window. Returns {ids, moved_by_mm: [dx, dy]}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SideBySideParams {
    /// The objects to lay out, in this order; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
}

fn run_side_by_side(
    s: &mut Session,
    p: SideBySideParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let units = units_named(&s.doc().document, &p.ids, &ids);
    let report = place_side_by_side(s, &ids, &units)?;
    Ok(json!({ "ids": ids_json(&ids), "report": report.to_json() }))
}

/// Lays out `ids`, new objects outside every group, as `arrange.side_by_side`
/// does. Returns the checks at their new places.
pub(crate) fn side_by_side(s: &mut Session, ids: &[ObjectId]) -> Result<Report, CommandError> {
    let named: Vec<u64> = ids.iter().map(|id| id.0).collect();
    let units = units_named(&s.doc().document, &named, ids);
    place_side_by_side(s, ids, &units)
}

fn place_side_by_side(
    s: &mut Session,
    ids: &[ObjectId],
    units: &[ObjectId],
) -> Result<Report, CommandError> {
    let area = cutting_area(s)?;
    let mw = knife_of(s);
    let doc = &s.doc().document;
    refuse_members(doc, units)?;
    // What has a box, in the order given, with the objects that move for it.
    let items: Vec<(Vec<ObjectId>, Rect)> = units
        .iter()
        .filter_map(|unit| {
            let leaves = unit_leaves(doc, *unit);
            let found = leaves
                .iter()
                .filter_map(|id| doc.get(*id))
                .filter_map(|o| arrange_bounds(o, mw))
                .reduce(|a, b| a.union(b))?;
            Some((leaves, found))
        })
        .collect();
    let sizes: Vec<kurbo::Size> = items.iter().map(|(_, b)| b.size()).collect();
    // The projections of what moves follow it, so they take no place.
    let mut moved: Vec<ObjectId> = items.iter().flat_map(|(l, _)| l.clone()).collect();
    let set: std::collections::BTreeSet<ObjectId> = moved.iter().copied().collect();
    moved.extend(doc.objects.iter().map(|o| o.id).filter(|id| {
        !set.contains(id) && set.contains(&crate::projection::redirect_one(doc, *id))
    }));
    let mut taken = beside_of(doc, &moved, mw).taken;
    let earlier = Around::of(s, s.doc()).ready()?;
    let spacing_mm = s.prefs.object_distance();
    taken.extend(earlier.obstacles_for(doc, &moved, spacing_mm));
    let places = placement::side_by_side(&sizes, &taken, area, spacing_mm);
    let doc = &mut s.doc_mut().document;
    for ((leaves, from), to) in items.into_iter().zip(places) {
        let d = to - from.origin();
        // Already there, but for the last bits of a box: moving it would
        // be an undo step that changes nothing a person can see.
        if d.hypot() > 1e-3 {
            for id in redirect(doc, &leaves) {
                translate(object_mut(doc, id)?, d);
            }
        }
    }
    // The checks at the new places; what reading the files found is the
    // import's to say.
    Ok(super::object::report_of(s, ids, Vec::new()))
}

command!(
    ArrangeSideBySide,
    id: "arrange.side_by_side",
    title: "Arrange imported files",
    mutates: true,
    params: SideBySideParams,
    run: run_side_by_side,
    description: "Puts objects next to each other in reading order, in one undo step: from the top left of the cutting area to the right, apart by the distance set in Settings, a new row when the row is full, in the order of ids. Other objects stay where they are, and a place nearer than that to one is skipped: every other visible object counts by its box, in every step, and so does the frame of every Auto-arrange or Auto-copy group that keeps clear of other objects (as for object.place_beside). An object the rows have no room for takes the first free place of the cutting area; only when there is none do the rows go on below it (the report says outside_area). A roll has the length for more rows. The window runs it after an import of several files, so one edit.undo gives each file the place object.import gave it. A group moves as one. Refused for an object inside an Auto-arrange or Auto-copy group. An empty ids list means the current selection. Units mm, origin the 0,0 of the grid printed on the mat, y down. When the person switched earlier cuts on for the machine and ticked jobs, the objects also keep the distance set there from what those jobs cut on the same sheet, and the reply has earlier_cuts: {distance_mm, too_near: [ids], missing: [a ticked job whose place is not known, with the reason], warnings: [text]}; tell the person every warning. Returns {ids, report: {shapes, issues}}: the checks of the objects at their new places.",
);

fn run_next_to_earlier(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    let d = match around::place_block(s)? {
        around::Placed::Free => return Ok(json!({ "placed": "free" })),
        around::Placed::NoRoom => return Ok(json!({ "placed": "no_room", "why": NO_ROOM })),
        around::Placed::Moved(d) => d,
    };
    // All of it, hidden and skipped objects too: it stays one design.
    let doc = &mut s.doc_mut().document;
    let all: Vec<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
    for id in redirect(doc, &all) {
        translate(object_mut(doc, id)?, d);
    }
    Ok(json!({ "placed": "moved", "moved_by_mm": [d.x, d.y] }))
}

command!(
    ArrangeNextToEarlierCuts,
    id: "arrange.next_to_earlier_cuts",
    title: "Place next to earlier cuts",
    mutates: true,
    params: NoParams,
    run: run_next_to_earlier,
    description: "Moves the whole design as one block, never turned, to the free spot of the cutting area nearest to where it is, clear of the earlier cuts the person ticked for the sheet on the mat. Only the person switches earlier cuts on and ticks jobs, in the window; while they are off, on a roll, or with nothing ticked, the design stays. FlatCraft cannot see the mat: it only knows the ticked jobs. The design moves when one of its objects lies on an earlier cut or nearer than the distance the person set, as it is cut (mirrored when the job is mirrored), or when its weeding lines may run over one. Each step keeps clear of the cuts on its own sheet, and the spot is free for all of them. Hidden and skipped objects move along. Units mm, on a 1 mm grid. Returns {placed: 'free' (it was clear, nothing changed), 'moved' or 'no_room' (nothing moved, with why), moved_by_mm: [dx, dy] when it moved, earlier_cuts: {distance_mm, too_near: [ids], missing: [a ticked job whose place is not known, with the reason], warnings: [text]} when something is ticked}. Tell the person every warning: a job in missing was not kept clear of.",
);

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_core::document::{Document, JobSettings, Source};
    use flatcraft_core::geometry::CutPath;
    use kurbo::Point;

    #[test]
    fn an_object_that_does_not_fit_keeps_its_exact_centre() {
        let mut doc = Document::new(JobSettings::single(
            String::new(),
            String::new(),
            String::new(),
        ));
        let path = kurbo::BezPath::from_vec(vec![
            kurbo::PathEl::MoveTo(Point::new(0.0, 0.0)),
            kurbo::PathEl::LineTo(Point::new(1.0, 1.0)),
        ]);
        let id = doc.add(
            "line".into(),
            Source::Svg {
                name: "line".into(),
                bytes: Vec::new().into(),
            },
            vec![CutPath {
                path,
                color: None,
                label: None,
                paint: Default::default(),
            }],
        );
        let o = doc.get_mut(id).unwrap();
        o.transform.center_mm = Point::new(0.1, 0.1);
        // 0.1 + 0.7 - 0.7 is not 0.1 in floating point.
        assert!(!place(
            o,
            Vec2::new(0.7, 0.7),
            Rect::new(50.0, 50.0, 60.0, 60.0),
            Default::default()
        ));
        assert_eq!(o.transform.center_mm, Point::new(0.1, 0.1));
    }
}
