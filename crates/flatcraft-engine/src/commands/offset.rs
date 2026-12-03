//! `object.offset`: a linked outline at a distance around objects.

use std::collections::BTreeSet;
use std::sync::Arc;

use flatcraft_core::document::{CutOptions, Document, Object, ObjectId, Source};
use flatcraft_core::offset::{Basis, Corners, Offset, OffsetSource, Side};
use flatcraft_core::transform::Transform;
use kurbo::Rect;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::object::report_of;
use super::{command, ids_json, knife_of, placed_bounds, rect_json, resolve_units, unit_leaves};
use crate::offset::links::linked;
use crate::offset::{Params, SOURCE_NAME, input_of};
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

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OffsetParams {
    /// Object or group ids; empty means the current selection. A group counts as one unit.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// How far the outline lies from the shape, in mm. Required, 0.1 to 40; out of range is refused, never clamped. The window starts with 3.
    #[schemars(range(min = 0.1, max = 40))]
    pub distance_mm: f64,
    /// outside (default): around the shape. inside: within it. both: one ring outside and one inside.
    #[serde(default)]
    pub side: SideParam,
    /// round (default) or sharp corners.
    #[serde(default)]
    pub corners: CornersParam,
    /// true (default): holes in the shape are left out, so the outline goes only around the outer edge.
    #[serde(default = "yes")]
    pub fill_holes: bool,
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
        fill_holes: p.fill_holes,
        cut_original: p.cut_original,
        basis: Basis::default(),
    };
    let doc = &s.doc().document;
    let mut per_unit = Vec::new();
    for unit in &units {
        let sources = sources_of_unit(doc, *unit)?;
        let objects: Vec<&Object> = sources.iter().filter_map(|id| doc.get(*id)).collect();
        let input = input_of(&objects, Params::of(&settings));
        if input.area.is_empty() && input.lines.is_empty() {
            return Err(named(NOTHING_TO_OUTLINE, &unit_name(doc, *unit)));
        }
        // A group's outline goes into the group itself, so it never lands
        // in a subgroup (which could then not be offset on its own); an
        // object's goes where the object is.
        let parent = if doc.group_node(*unit).is_some() {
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
        o.parent = plan.parent;
        o.offset = Some(offset);
        crate::offset::object::build(&mut o, &objects);
        if o.geometry.is_empty() {
            let d = crate::report::mm(p.distance_mm);
            return Err(CommandError::Refused(
                NOTHING_LEFT.replace("{d}", d.trim_end_matches(" mm")),
            ));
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
    Ok(offset_reply(s, &created))
}

/// The reply of a command that made or changed outlines `ids`:
/// `{created: [id], outlines: [{id, sources: [id], bounds_mm, rings,
/// parts_lost}], report}`.
pub fn offset_reply(s: &Session, ids: &[ObjectId]) -> Value {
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
        "created": ids_json(ids),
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
    description: "Makes a linked outline at a distance around objects (the window's Offset), in one undo step; the new outlines become the selection. ids are objects or groups; an empty list means the current selection. A group counts as one unit and its objects are the sources (an earlier outline of the same group is left out, so a group can be offset again for layered borders). distance_mm is required, 0.1 to 40 mm; out of range is refused, never clamped. side: outside (default), inside, or both (one ring outside and one inside). corners: round (default) or sharp. fill_holes (default true): holes are left out, so the outline goes only around the outer edge. one_outline (default false): false makes one outline per unit, true one outline around every unit together. cut_original (default false): false leaves the originals uncut while the outline is linked, true cuts them too. Each outline is a new object named \"<name> outline\" (\"Outline N\" for one outline around several units), with the keep mode of its first source, right in front of its frontmost source. A group's outline goes into that group, an object's into the object's group (one outline around several units: the first unit's). An outline follows its sources: when they move, turn, mirror, scale or change, it is made again, until object.detach_offset makes it a plain shape. Refused, and nothing changes, for: no objects, a test pattern, an outline as a source (detach it first, or offset its original with a bigger distance), a picture that is not traced yet, an object with nothing to outline, a distance out of range, and an inside outline that leaves nothing. Returns {created: [id], outlines: [{id, sources: [id], bounds_mm: {x0,y0,x1,y1}, rings (closed lines of the outline), parts_lost (parts with no inside outline)}], report: {shapes, issues} (see document.check)}.",
);
