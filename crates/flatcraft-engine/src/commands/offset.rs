//! `object.offset`: a linked outline at a distance around objects.

use std::collections::BTreeSet;
use std::sync::Arc;

use flatcraft_core::document::{CutOptions, Document, Object, ObjectId, Source};
use flatcraft_core::offset::{Basis, Corners, Ends, Offset, OffsetSource, Side};
use flatcraft_core::transform::Transform;
use kurbo::Rect;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::object::report_of;
use super::{
    check_exists, command, ids_json, knife_of, placed_bounds, rect_json, resolve_ids,
    resolve_units, unit_leaves,
};
use crate::offset::links::{detach, linked};
use crate::offset::{Params, SOURCE_NAME, input_of, only_lines};
use crate::session::{CommandError, Origin, Session};

/// Refused: a test pattern gets no outline.
pub const TEST_PATTERN: &str =
    "'{name}' is a test pattern. It is always cut as it is, so it gets no outline.";
/// Refused: a linked outline is never a source.
pub const IS_OUTLINE: &str = "'{name}' is an outline already. Detach it first, or offset its original with a bigger distance.";
/// Refused: a picture without cut lines.
pub const NOT_TRACED: &str =
    "'{name}' is a picture that is not traced yet. Trace it first, then offset its cut lines.";
/// Refused: no lines and no area.
pub const NOTHING_TO_OUTLINE: &str = "'{name}' has nothing to outline: no lines and no area.";
/// Refused: an inside outline that leaves nothing.
pub const NOTHING_LEFT: &str = "Nothing would be left: {d} mm inside is more than half of the narrowest part. Use a smaller distance or Outside.";

fn named(text: &str, name: &str) -> CommandError {
    CommandError::Refused(text.replace("{name}", name))
}

fn nothing_left(distance_mm: f64) -> CommandError {
    let d = crate::report::mm(distance_mm);
    CommandError::Refused(NOTHING_LEFT.replace("{d}", d.trim_end_matches(" mm")))
}

/// Which side of a shape the outline lies on.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SideParam {
    /// Around the outside of the shape (default).
    #[default]
    Outside,
    /// Inside the shape.
    Inside,
    /// Two rings, one outside and one inside: a band along the edge.
    Both,
}

impl From<SideParam> for Side {
    fn from(p: SideParam) -> Self {
        match p {
            SideParam::Outside => Side::Outside,
            SideParam::Inside => Side::Inside,
            SideParam::Both => Side::Both,
        }
    }
}

/// How the outline turns at a corner.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum CornersParam {
    /// Rounded corners (default).
    #[default]
    Round,
    /// Pointed corners; very sharp ones are cut off flat.
    Sharp,
}

impl From<CornersParam> for Corners {
    fn from(p: CornersParam) -> Self {
        match p {
            CornersParam::Round => Corners::Round,
            CornersParam::Sharp => Corners::Sharp,
        }
    }
}

/// How the outline of a line looks where the line ends.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EndsParam {
    /// A half circle past the end, like a felt pen.
    #[default]
    Round,
    /// Past the end by the distance, with corners.
    Square,
    /// Exactly where the line stops.
    Flat,
}

impl From<EndsParam> for Ends {
    fn from(p: EndsParam) -> Self {
        match p {
            EndsParam::Round => Ends::Round,
            EndsParam::Square => Ends::Square,
            EndsParam::Flat => Ends::Flat,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OffsetParams {
    /// Object or group ids; empty means the current selection. A group counts as one unit.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// How far the outline lies from the shape, in mm; for a line this is half its thickness. Required, 0.1 to 40; out of range is refused, never clamped. The window starts with 3.
    #[schemars(range(min = 0.1, max = 40))]
    pub distance_mm: f64,
    /// outside (default): around the shape. inside: within it. both: one ring outside and one inside.
    #[serde(default)]
    pub side: SideParam,
    /// round (default) or sharp corners.
    #[serde(default)]
    pub corners: CornersParam,
    /// How the ends of lines look: round, square (past the end by the distance) or flat (exactly where the line stops). When not given they follow corners: round for round, square for sharp. Filled shapes have no ends.
    #[serde(default)]
    pub ends: Option<EndsParam>,
    /// true: holes in the shape are left out, so the outline goes only around the outer edge. When not given: true, but false for lines (nothing filled and at least one open line), so loops stay open.
    #[serde(default)]
    pub fill_holes: Option<bool>,
    /// false (default): one outline per unit. true: one outline around every unit together.
    #[serde(default)]
    pub one_outline: bool,
    /// false (default): the originals are not cut while the outline is linked, only the outline is. true: the originals are cut too.
    #[serde(default)]
    pub cut_original: bool,
}

/// One outline to make: its name, its sources and the group it goes in.
struct Plan {
    name: String,
    sources: Vec<ObjectId>,
    parent: Option<ObjectId>,
}

/// The name of a unit: an object's name or a group's.
fn unit_name(doc: &Document, unit: ObjectId) -> String {
    match doc.group_node(unit) {
        Some(g) => g.name.clone(),
        None => doc.get(unit).map(|o| o.name.clone()).unwrap_or_default(),
    }
}

/// The sources of `unit`: the object itself, or every object of the group
/// except its linked outlines whose sources all lie in the group (an
/// earlier Offset of the same group). Refuses a unit whose sources would
/// hold a linked outline, a test pattern or an untraced picture.
fn sources_of_unit(doc: &Document, unit: ObjectId) -> Result<Vec<ObjectId>, CommandError> {
    let leaves = unit_leaves(doc, unit);
    let all: BTreeSet<ObjectId> = leaves.iter().copied().collect();
    let own_outline = |id: &ObjectId| {
        doc.get(*id)
            .and_then(|o| o.offset.as_ref())
            .is_some_and(|f| f.sources.iter().all(|s| all.contains(&s.object)))
    };
    let sources: Vec<ObjectId> = if doc.group_node(unit).is_some() {
        leaves
            .iter()
            .copied()
            .filter(|id| !own_outline(id))
            .collect()
    } else {
        leaves.clone()
    };
    // A bridge cuts nothing of its own, so it has no outline: the bridges
    // of a group are passed by.
    let sources = super::bridge::without_bridges(doc, &sources, super::bridge::NO_CUT)?;
    if sources.is_empty() {
        let name = leaves.first().map(|id| unit_name(doc, *id));
        return Err(named(IS_OUTLINE, &name.unwrap_or_default()));
    }
    for id in &sources {
        let Some(o) = doc.get(*id) else { continue };
        if linked(doc, *id) {
            return Err(named(IS_OUTLINE, &o.name));
        }
        if o.test_pattern.is_some() {
            return Err(named(TEST_PATTERN, &o.name));
        }
        if matches!(o.source, Source::Raster { .. }) && o.geometry.is_empty() {
            return Err(named(NOT_TRACED, &o.name));
        }
    }
    Ok(sources)
}

/// The first of "Outline 1", "Outline 2", ... no object or group has.
fn free_outline_name(doc: &Document) -> String {
    (1..)
        .map(|n| format!("Outline {n}"))
        .find(|name| {
            doc.objects.iter().all(|o| o.name != *name)
                && doc.groups.iter().all(|g| g.name != *name)
        })
        .unwrap_or_default()
}

fn run_offset(s: &mut Session, p: OffsetParams, _: Origin) -> Result<Value, CommandError> {
    let (_, units) = resolve_units(s, &p.ids)?;
    let settings = Offset {
        sources: Vec::new(),
        distance_mm: p.distance_mm,
        side: p.side.into(),
        corners: p.corners.into(),
        ends: p.ends.map(Ends::from),
        // Settled for each outline by its sources when not given.
        fill_holes: p.fill_holes.unwrap_or(true),
        cut_original: p.cut_original,
        basis: Basis::default(),
    };
    let doc = &s.doc().document;
    // The outline goes into the active step, with its shapes.
    let step = crate::steps::active(doc);
    let mut per_unit = Vec::new();
    for unit in &units {
        let sources = sources_of_unit(doc, *unit)?;
        if sources
            .iter()
            .filter_map(|id| doc.get(*id))
            .any(|o| o.step != step)
        {
            return Err(CommandError::Refused(crate::steps::OUTLINE.into()));
        }
        let objects: Vec<&Object> = sources.iter().filter_map(|id| doc.get(*id)).collect();
        let input = input_of(&objects, Params::of(&settings));
        if input.area.is_empty() && input.lines.is_empty() {
            return Err(named(NOTHING_TO_OUTLINE, &unit_name(doc, *unit)));
        }
        // A group's outline goes into the group itself, so it never lands
        // in a subgroup (which could then not be offset on its own); an
        // object's goes where the object is. An Auto-arrange group does
        // not place its own outline, so that one goes beside the group.
        let parent = if doc
            .group_node(*unit)
            .is_some_and(|n| n.auto_arrange.is_some())
        {
            doc.get(*unit).and_then(|o| o.parent)
        } else if doc.group_node(*unit).is_some() {
            Some(*unit)
        } else {
            doc.get(*unit).and_then(|o| o.parent)
        };
        per_unit.push(Plan {
            name: format!("{} outline", unit_name(doc, *unit)),
            sources,
            parent,
        });
    }
    let plans = if p.one_outline && per_unit.len() > 1 {
        let parent = per_unit[0].parent;
        let mut sources = Vec::new();
        for id in per_unit.into_iter().flat_map(|u| u.sources) {
            if !sources.contains(&id) {
                sources.push(id);
            }
        }
        vec![Plan {
            name: free_outline_name(doc),
            sources,
            parent,
        }]
    } else {
        per_unit
    };
    let doc = &mut s.doc_mut().document;
    let mut created = Vec::new();
    for plan in plans {
        let mut offset = settings.clone();
        offset.sources = plan
            .sources
            .iter()
            .map(|id| OffsetSource { object: *id })
            .collect();
        offset.check().map_err(CommandError::InvalidParams)?;
        let id = doc.take_id();
        let objects: Vec<&Object> = plan.sources.iter().filter_map(|i| doc.get(*i)).collect();
        offset.fill_holes = p.fill_holes.unwrap_or_else(|| !only_lines(&objects));
        let first = objects[0];
        let mut o = Object::shape_only(
            Arc::default(),
            Rect::ZERO,
            Transform::default(),
            CutOptions::default(),
        );
        o.id = id;
        o.name = plan.name;
        o.source = Source::Svg {
            name: SOURCE_NAME.to_string(),
            bytes: Arc::from(Vec::new()),
        };
        o.keep = first.keep;
        o.step = step;
        o.parent = plan.parent;
        o.offset = Some(offset);
        crate::offset::object::build(&mut o, &objects);
        if o.geometry.is_empty() {
            return Err(nothing_left(p.distance_mm));
        }
        let at = doc
            .objects
            .iter()
            .rposition(|x| plan.sources.contains(&x.id))
            .map_or(doc.objects.len(), |i| i + 1);
        doc.objects.insert(at, o);
        created.push(id);
    }
    s.doc_mut().selection = created.iter().copied().collect();
    Ok(offset_reply(s, &created, &created))
}

/// The reply of a command that made the outlines `created` and made or
/// changed the outlines `ids`: `{created: [id], outlines: [{id, sources:
/// [id], bounds_mm, rings, parts_lost}], report}`.
pub fn offset_reply(s: &Session, created: &[ObjectId], ids: &[ObjectId]) -> Value {
    let knife = knife_of(s);
    let doc = &s.doc().document;
    let outlines: Vec<Value> = ids
        .iter()
        .filter_map(|id| doc.get(*id))
        .map(|o| {
            let offset = o.offset.as_ref();
            let parts_lost = offset
                .and_then(|f| f.basis.0.as_ref())
                .map_or(0, |b| b.facts.parts_lost);
            json!({
                "id": o.id.0,
                "sources": offset.map(|f| ids_json(&f.source_ids())).unwrap_or(json!([])),
                "bounds_mm": placed_bounds(o, knife).map(rect_json).unwrap_or(Value::Null),
                "rings": o.geometry.len(),
                "parts_lost": parts_lost,
            })
        })
        .collect();
    json!({
        "created": ids_json(created),
        "outlines": outlines,
        "report": report_of(s, ids, Vec::new()).to_json(),
    })
}

command!(
    ObjectOffset,
    id: "object.offset",
    title: "Offset",
    mutates: true,
    params: OffsetParams,
    run: run_offset,
    description: "Makes a linked outline at a distance around objects (the window's Offset), in one undo step; the new outlines become the selection. ids are objects or groups; an empty list means the current selection. A group counts as one unit and its objects are the sources (an earlier outline of the same group is left out, so a group can be offset again for layered borders). distance_mm is required, 0.1 to 40 mm; out of range is refused, never clamped. side: outside (default), inside, or both (one ring outside and one inside). corners: round (default) or sharp. A line becomes a shape as thick as twice the distance, so for a line distance_mm is half its thickness; ends says how it ends: round, square (past the end by the distance) or flat (exactly where the line stops); when not given, the ends follow the corners. fill_holes: true leaves holes out, so the outline goes only around the outer edge; when not given it is true, but false for lines (nothing filled and at least one open line; closed contours alone count as shapes), so loops stay open. one_outline (default false): false makes one outline per unit, true one outline around every unit together. cut_original (default false): false leaves the originals uncut while the outline is linked, true cuts them too. Each outline is a new object named \"<name> outline\" (\"Outline N\" for one outline around several units), with the keep mode of its first source, right in front of its frontmost source. A group's outline goes into that group (an Auto-arrange or Auto-copy group's goes beside it, because the group does not place it), an object's into the object's group (one outline around several units: the first unit's). An outline follows its sources: when they move, turn, mirror, scale or change, it is made again, until object.detach_offset makes it a plain shape. The outline goes into the active step (see steps.list), and its sources must be in it: objects of another step are refused with \"The outline and its shapes must be in the same step. Project the shapes into this step first.\" Refused, and nothing changes, for: no objects, a test pattern, an outline as a source (detach it first, or offset its original with a bigger distance), a picture that is not traced yet, an object with nothing to outline, a distance out of range, and an inside outline that leaves nothing. Returns {created: [id], outlines: [{id, sources: [id], bounds_mm: {x0,y0,x1,y1}, rings (closed lines of the outline), parts_lost (parts with no inside outline)}], report: {shapes, issues} (see document.check)}. An outline of a copy in an Auto-copy group (see group.auto_copy) is refused with \"An Auto-copy group only holds copies of its own object.\"",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetOffsetParams {
    /// The linked outline to change.
    pub id: u64,
    /// How far the outline lies from the shape, in mm (for a line: half its thickness), 0.1 to 40; out of range is refused, never clamped.
    #[schemars(range(min = 0.1, max = 40))]
    pub distance_mm: Option<f64>,
    /// outside: around the shape. inside: within it. both: one ring outside and one inside.
    pub side: Option<SideParam>,
    /// round or sharp corners.
    pub corners: Option<CornersParam>,
    /// How the ends of lines look: round, square or flat.
    pub ends: Option<EndsParam>,
    /// true: holes in the shape are left out, so the outline goes only around the outer edge.
    pub fill_holes: Option<bool>,
    /// false: the originals are not cut while the outline is linked, only the outline is. true: the originals are cut too.
    pub cut_original: Option<bool>,
}

fn not_linked(id: u64) -> String {
    format!("object {id} is not a linked outline")
}

fn run_set_offset(s: &mut Session, p: SetOffsetParams, _: Origin) -> Result<Value, CommandError> {
    if p.distance_mm.is_none()
        && p.side.is_none()
        && p.corners.is_none()
        && p.ends.is_none()
        && p.fill_holes.is_none()
        && p.cut_original.is_none()
    {
        return Err(CommandError::InvalidParams(
            "give at least one of distance_mm, side, corners, ends, fill_holes and cut_original"
                .into(),
        ));
    }
    let id = ObjectId(p.id);
    let doc = &s.doc().document;
    check_exists(doc, id)?;
    let Some(old) = doc.get(id).and_then(|o| o.offset.clone()) else {
        return Err(CommandError::InvalidParams(format!(
            "{}; object.offset makes one",
            not_linked(p.id)
        )));
    };
    let mut new = old.clone();
    new.distance_mm = p.distance_mm.unwrap_or(old.distance_mm);
    new.side = p.side.map_or(old.side, Side::from);
    new.corners = p.corners.map_or(old.corners, Corners::from);
    new.ends = p.ends.map(Ends::from).or(old.ends);
    new.fill_holes = p.fill_holes.unwrap_or(old.fill_holes);
    new.cut_original = p.cut_original.unwrap_or(old.cut_original);
    new.check().map_err(CommandError::InvalidParams)?;
    if new == old {
        // The stored settings: no undo step, not dirty.
        s.mark_no_user_change();
        return Ok(offset_reply(s, &[], &[id]));
    }
    let mut o = doc.get(id).cloned().expect("checked above");
    let reshaped = Params::of(&new) != Params::of(&old);
    o.offset = Some(new);
    if reshaped {
        // Only the shape settings make the outline again; cut_original
        // alone leaves it as it is, also when nothing is left of it.
        let sources = crate::offset::links::built_from(doc, &o, &doc.overflow_leaves());
        crate::offset::object::build(&mut o, &sources);
        if o.geometry.is_empty() {
            return Err(nothing_left(
                o.offset.as_ref().map_or(0.0, |f| f.distance_mm),
            ));
        }
    }
    if let Some(slot) = s.doc_mut().document.get_mut(id) {
        *slot = o;
    }
    Ok(offset_reply(s, &[], &[id]))
}

command!(
    ObjectSetOffset,
    id: "object.set_offset",
    title: "Offset",
    mutates: true,
    params: SetOffsetParams,
    run: run_set_offset,
    description: "Changes the settings of one linked outline (the window's Outline section), in one undo step; a change of cut_original alone is one undo step too, and the stored values change nothing and record no step. id is the outline. Give at least one of distance_mm (0.1 to 40 mm, for a line half its thickness; out of range is refused, never clamped), side (outside, inside or both), corners (round or sharp), ends (of lines: round, square or flat), fill_holes and cut_original (see object.offset); the others stay. Its sources and one_outline cannot change: make a new outline with object.offset for that. A change of distance, side, corners, ends or fill_holes makes the outline again from its sources; cut_original alone does not. Ends that were never given follow the corners, so give ends too when only the corners of a line shall change. Refused, and nothing changes, for: no setting given, an id that is not a linked outline, a distance out of range, and an inside outline that leaves nothing. Returns {created: [] (always empty), outlines: [{id, sources: [id], bounds_mm: {x0,y0,x1,y1}, rings, parts_lost}], report: {shapes, issues} (see document.check)}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetachOffsetParams {
    /// Linked outline ids, or groups (the linked outlines in them); empty means the linked outlines of the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
}

/// Refused: a group or selection without a linked outline.
const NO_OUTLINE: &str = "there is no linked outline among the given objects";

fn run_detach_offset(
    s: &mut Session,
    p: DetachOffsetParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let resolved = resolve_ids(s, &p.ids)?;
    let doc = &s.doc().document;
    // An object id given as such must be a linked outline; a group or the
    // selection stands for the linked outlines among its objects.
    if let Some(raw) = p
        .ids
        .iter()
        .find(|raw| doc.get(ObjectId(**raw)).is_some() && !linked(doc, ObjectId(**raw)))
    {
        return Err(CommandError::InvalidParams(not_linked(*raw)));
    }
    let ids: Vec<ObjectId> = resolved.into_iter().filter(|id| linked(doc, *id)).collect();
    if ids.is_empty() {
        return Err(CommandError::InvalidParams(NO_OUTLINE.into()));
    }
    let doc = &mut s.doc_mut().document;
    let mut skipped = Vec::new();
    for id in &ids {
        for source in detach(doc, *id) {
            if !skipped.contains(&source) {
                skipped.push(source);
            }
        }
    }
    Ok(json!({
        "detached": ids_json(&ids),
        "skipped_originals": ids_json(&skipped),
    }))
}

command!(
    ObjectDetachOffset,
    id: "object.detach_offset",
    title: "Detach outline",
    mutates: true,
    params: DetachOffsetParams,
    run: run_detach_offset,
    description: "Makes linked outlines plain shapes (the window's Detach), in one undo step: they stop following their sources and keep their shape, place and name. What is cut stays the same: an original an outline left uncut (its cut_original false) gets Skip (cut_enabled false, see object.set_cut), unless another linked outline still leaves it uncut. Undo links them again. ids are linked outlines, or groups: a group stands for the linked outlines in it, at any depth; an empty list means the linked outlines of the current selection. Refused, and nothing changes, when an object id given is not a linked outline, or when the groups or the selection hold no linked outline. object.detach does the same and makes projections plain too. Not to be confused with object.unlink (the link to an imported file) or object.unlink_copies (linked copies). Returns {detached: [id], skipped_originals: [id] (the originals it set to Skip)}.",
);
