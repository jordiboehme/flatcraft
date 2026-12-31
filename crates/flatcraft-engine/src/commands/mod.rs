//! Registry commands and the helpers they share.

pub mod arrange;
pub mod auto_group;
pub mod basic_shape;
pub mod bridge;
pub mod check;
pub mod clipboard;
pub mod colours;
pub mod cut_list;
pub mod debug;
pub mod earlier;
pub mod edit;
pub mod export;
pub mod group;
pub mod handwriting;
pub mod import;
pub mod job;
pub mod jobs;
pub mod journal;
pub mod line_styles;
pub mod machines;
pub mod materials;
pub mod meta;
pub mod notes;
pub mod object;
pub mod offset;
pub mod paste;
pub mod profiles;
pub mod project;
pub mod selection;
pub mod shapes;
pub mod sources;
pub mod steps;
pub mod text;
pub mod tools;

use flatcraft_core::document::{Document, JobSettings, Object, ObjectId};
use flatcraft_core::geometry::bounds;
use flatcraft_device::{Media, PlotterProfile, ProfileError};
use kurbo::{Point, Rect, Vec2};
use serde::de::DeserializeOwned;

use crate::auto_group::{Kind, Texts, texts};
use crate::cutgeom::Knife;
use crate::session::{CommandError, Session};

/// Defines a unit struct that implements `Command` by parsing `$params` and
/// calling `$run(session, params, origin)`.
macro_rules! command {
    (
        $ty:ident,
        id: $id:literal,
        title: $title:literal,
        mutates: $mutates:expr,
        $(session: $session:expr,)?
        params: $params:ty,
        run: $run:path,
        description: $desc:expr $(,)?
    ) => {
        pub struct $ty;

        impl $crate::registry::Command for $ty {
            fn id(&self) -> &'static str {
                $id
            }
            fn title(&self) -> &'static str {
                $title
            }
            fn description(&self) -> &'static str {
                $desc
            }
            fn params_schema(&self) -> schemars::Schema {
                schemars::schema_for!($params)
            }
            fn mutates_document(&self) -> bool {
                $mutates
            }
            fn changes_session(&self) -> bool {
                false $(|| $session)?
            }
            fn run(
                &self,
                s: &mut $crate::session::Session,
                params: serde_json::Value,
                origin: $crate::session::Origin,
            ) -> Result<serde_json::Value, $crate::session::CommandError> {
                let p: $params = $crate::commands::parse(params)?;
                $run(s, p, origin)
            }
        }
    };
}
pub(crate) use command;

/// Adds where a long command's result landed to `out` (an object):
/// `doc_id` and `document_name` (the project file's name without its
/// extension, null for a document never saved). A long command runs off
/// the session lock and stays in the document it began in, so the
/// caller can tell it from the one active now.
pub(crate) fn landed(s: &Session, mut out: serde_json::Value) -> serde_json::Value {
    let st = s.doc();
    if let Some(o) = out.as_object_mut() {
        o.insert("doc_id".into(), st.id().into());
        let name = st
            .path
            .as_deref()
            .and_then(std::path::Path::file_stem)
            .map(|n| n.to_string_lossy().into_owned());
        o.insert("document_name".into(), name.into());
    }
    out
}

/// Params of commands that take none.
#[derive(Debug, serde::Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

/// Parses params; `null` counts as `{}`. Unknown fields are refused.
pub(crate) fn parse<P: DeserializeOwned>(params: serde_json::Value) -> Result<P, CommandError> {
    let params = if params.is_null() {
        serde_json::Value::Object(Default::default())
    } else {
        params
    };
    serde_json::from_value(params).map_err(|e| CommandError::InvalidParams(e.to_string()))
}

/// The objects a command works on: `ids` if given, else the selection.
/// A group id stands for every object in the group (see
/// [`flatcraft_core::nodes`]). Every id must exist. Objects come in the
/// order given (a group's in document order), each once.
pub(crate) fn resolve_ids(s: &Session, ids: &[u64]) -> Result<Vec<ObjectId>, CommandError> {
    let doc = s.doc();
    let given: Vec<u64> = if ids.is_empty() {
        doc.selection.iter().map(|i| i.0).collect()
    } else {
        ids.to_vec()
    };
    if given.is_empty() {
        return Err(CommandError::InvalidParams(
            "no object ids given and nothing is selected".into(),
        ));
    }
    let out = expand_ids(&doc.document, &given)?;
    if out.is_empty() {
        return Err(CommandError::InvalidParams(
            "the given groups hold no objects".into(),
        ));
    }
    Ok(out)
}

/// The objects of `ids` as given (no selection fallback): an object id
/// stands for itself, a group id for every object in the group, at any
/// depth. Every id must exist. Objects come in the order given (a group's
/// in document order), each once. Every command that takes object ids
/// goes through here, so each one takes a group id too.
pub(crate) fn expand_ids(doc: &Document, ids: &[u64]) -> Result<Vec<ObjectId>, CommandError> {
    let tree = (!doc.groups.is_empty()).then(|| doc.tree());
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for raw in ids {
        let id = ObjectId(*raw);
        check_node(doc, id)?;
        let leaves = match &tree {
            Some(t) if t.is_group(id) => t.leaves_of(id),
            _ => vec![id],
        };
        for leaf in leaves {
            if seen.insert(leaf) {
                out.push(leaf);
            }
        }
    }
    Ok(out)
}

/// What moves as one for the objects `leaves` (see
/// [`flatcraft_core::nodes::Tree::units`]): whole groups, and objects
/// picked inside a group or outside any. In document order.
pub(crate) fn units_of(doc: &Document, leaves: &[ObjectId]) -> Vec<ObjectId> {
    if doc.groups.is_empty() {
        return leaves.to_vec();
    }
    doc.tree().units(leaves)
}

/// The units of the objects `leaves` that the ids `given` named
/// ([`expand_ids`] of them): [`units_of`], except that an Auto-arrange
/// group with a single object is the unit only when its own id (or the id
/// of a group around it) is among `given`. Its object's id names that
/// object, a member. A group with 2 or more objects all named is whole,
/// as for any group. `given` empty (the selection) gives [`units_of`].
/// `Tree::units` stays as it is for the window and every other caller.
pub(crate) fn units_named(doc: &Document, given: &[u64], leaves: &[ObjectId]) -> Vec<ObjectId> {
    if given.is_empty() || !crate::auto_group::pass::has_auto(doc) {
        return units_of(doc, leaves);
    }
    let tree = doc.tree();
    let named: std::collections::BTreeSet<ObjectId> = given.iter().map(|i| ObjectId(*i)).collect();
    let set: std::collections::BTreeSet<ObjectId> = leaves.iter().copied().collect();
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for leaf in tree.expand(leaves) {
        let mut unit = leaf;
        for g in tree.ancestors(leaf) {
            let objects = tree.leaves_of(g);
            if !objects.iter().all(|l| set.contains(l)) {
                break;
            }
            // A lone member does not stand for its Auto-arrange group.
            let lone = tree.is_auto(g) && objects.len() == 1;
            if lone && !named.contains(&g) && !tree.ancestors(g).iter().any(|a| named.contains(a)) {
                break;
            }
            unit = g;
        }
        if seen.insert(unit) {
            out.push(unit);
        }
    }
    out
}

/// [`resolve_ids`], then the units of those objects ([`units_named`]):
/// `(objects, units)`.
pub(crate) fn resolve_units(
    s: &Session,
    ids: &[u64],
) -> Result<(Vec<ObjectId>, Vec<ObjectId>), CommandError> {
    let leaves = resolve_ids(s, ids)?;
    let units = units_named(&s.doc().document, ids, &leaves);
    Ok((leaves, units))
}

/// The objects of a unit: the object itself, or every object of the group.
pub(crate) fn unit_leaves(doc: &Document, unit: ObjectId) -> Vec<ObjectId> {
    if doc.group_node(unit).is_some() {
        doc.tree().leaves_of(unit)
    } else {
        vec![unit]
    }
}

/// What turns, flips or scales as one piece in `object.rotate`,
/// `object.mirror` and `object.scale`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PieceKind {
    /// An object on its own, about its own centre.
    Object(ObjectId),
    /// A whole group, about the centre of its box.
    Group(ObjectId),
    /// A linked outline (the first one) with its sources, joined to any
    /// unit that holds one of them: the sources turn as one piece about
    /// the centre of their combined box, as a group does.
    Outline(ObjectId),
}

/// One piece of [`pieces`].
#[derive(Debug, Clone)]
pub(crate) struct Piece {
    pub kind: PieceKind,
    /// The objects of the piece's units, outlines included.
    pub objects: Vec<ObjectId>,
    /// The objects that change: the piece's objects with every linked
    /// outline replaced by its sources ([`redirect`]). An outline is only
    /// ever carried by the follow pass.
    ///
    /// [`redirect`]: crate::offset::links::redirect
    pub leaves: Vec<ObjectId>,
    /// The groups whose own angle turns or flips with the piece.
    pub groups: Vec<ObjectId>,
}

/// The pieces of `units` (see [`units_of`]): a plain object or a whole
/// group is one piece; units joined by an outline link
/// ([`crate::offset::links::joined`]) are one piece of kind
/// [`PieceKind::Outline`]. In the order of `units`.
pub(crate) fn pieces(doc: &Document, units: &[ObjectId]) -> Vec<Piece> {
    use crate::offset::links::{joined, linked, redirect};
    joined(doc, units)
        .into_iter()
        .map(|list| {
            let all: Vec<ObjectId> = list.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
            let leaves = redirect(doc, &all);
            match list.as_slice() {
                [u] if !linked(doc, *u) && doc.group_node(*u).is_some() => {
                    let tree = doc.tree();
                    // A projected group turns through its original group,
                    // whose angle the projection follow pass copies back.
                    let mut groups: Vec<ObjectId> = Vec::new();
                    for g in doc.groups.iter().filter(|g| tree.within(g.id, *u)) {
                        let g = crate::projection::original_group(doc, g.id).unwrap_or(g.id);
                        if !groups.contains(&g) {
                            groups.push(g);
                        }
                    }
                    Piece {
                        kind: PieceKind::Group(*u),
                        objects: all,
                        leaves,
                        groups,
                    }
                }
                [u] if !linked(doc, *u) => Piece {
                    kind: PieceKind::Object(*u),
                    objects: all,
                    leaves,
                    groups: Vec::new(),
                },
                _ => {
                    let outline = all
                        .iter()
                        .copied()
                        .find(|id| linked(doc, *id))
                        .unwrap_or(list[0]);
                    let mut covered = all.clone();
                    covered.extend(leaves.iter().copied());
                    Piece {
                        kind: PieceKind::Outline(outline),
                        groups: covered_groups(doc, &covered),
                        objects: all,
                        leaves,
                    }
                }
            }
        })
        .collect()
}

/// The groups every object of which is in `leaves`: they turn and flip
/// with them.
pub(crate) fn covered_groups(doc: &Document, leaves: &[ObjectId]) -> Vec<ObjectId> {
    if doc.groups.is_empty() {
        return Vec::new();
    }
    let tree = doc.tree();
    doc.groups
        .iter()
        .filter(|g| {
            let l = tree.leaves_of(g.id);
            !l.is_empty() && l.iter().all(|x| leaves.contains(x))
        })
        .map(|g| g.id)
        .collect()
}

/// The objects of `ids` that count for their common box: the shown ones,
/// or all of them when every one is hidden. A hidden member of a group or
/// a selection is not part of its box, as the window draws it.
pub(crate) fn box_members<'a>(doc: &'a Document, ids: &[ObjectId]) -> Vec<&'a Object> {
    let objs: Vec<&Object> = ids.iter().filter_map(|id| doc.get(*id)).collect();
    let any_shown = objs.iter().any(|o| o.visible);
    objs.into_iter()
        .filter(|o| o.visible || !any_shown)
        .collect()
}

/// The box of what is cut of `ids` together (objects, or units from
/// [`units_named`]: a group id stands for its objects; see
/// [`placed_bounds_or_center`] and [`box_members`]), `None` for no
/// objects. An Auto-arrange group counts by its frame instead of its
/// objects' boxes (the frame is the group's own size) when its id is in
/// `ids`, or when its 2 or more objects all are. A lone member's id is
/// that member. The frame of a group whose objects are all hidden does
/// not count.
pub(crate) fn common_box(doc: &Document, ids: &[ObjectId], knife: Knife) -> Option<Rect> {
    let (frames, rest) = frames_and_rest(doc, ids);
    box_members(doc, &rest)
        .into_iter()
        .map(|o| placed_bounds_or_center(o, knife))
        .chain(frames)
        .reduce(|a, b| a.union(b))
}

/// The frames of the Auto-arrange groups whose objects are all in `ids`,
/// and the objects of `ids` outside them.
fn frames_and_rest(doc: &Document, ids: &[ObjectId]) -> (Vec<Rect>, Vec<ObjectId>) {
    if doc.groups.is_empty() {
        return (Vec::new(), ids.to_vec());
    }
    let tree = doc.tree();
    let leaves = tree.expand(ids);
    if !crate::auto_group::pass::has_auto(doc) {
        return (Vec::new(), leaves);
    }
    let named: std::collections::BTreeSet<ObjectId> = ids.iter().copied().collect();
    let set: std::collections::BTreeSet<ObjectId> = leaves.iter().copied().collect();
    let mut frames = Vec::new();
    let mut covered = std::collections::BTreeSet::new();
    for g in &doc.groups {
        let Some(a) = &g.auto_arrange else {
            continue;
        };
        let objects = tree.leaves_of(g.id);
        let whole = named.contains(&g.id)
            || tree.ancestors(g.id).iter().any(|p| named.contains(p))
            || (objects.len() >= 2 && objects.iter().all(|l| set.contains(l)));
        if whole && !objects.is_empty() {
            // A hidden group takes no place: its objects stay in `rest`,
            // where `box_members` leaves them out next to shown ones.
            if objects
                .iter()
                .any(|l| doc.get(*l).is_some_and(|o| o.visible))
            {
                frames.push(a.frame);
                covered.extend(objects);
            }
        }
    }
    let rest = leaves
        .into_iter()
        .filter(|id| !covered.contains(id))
        .collect();
    (frames, rest)
}

/// Refuses with the `member_placed` text of the group's kind
/// ([`crate::auto_group::texts`]) when one of `units` lies inside an
/// Auto-arrange or Auto-copy group: the group places it, so it cannot be
/// moved, aligned, distributed or packed on its own. A bridge is never
/// placed by its group (it goes with its host), so it moves freely.
pub(crate) fn refuse_members(doc: &Document, units: &[ObjectId]) -> Result<(), CommandError> {
    if !crate::auto_group::pass::has_auto(doc) {
        return Ok(());
    }
    let tree = doc.tree();
    let is_bridge = |u: &ObjectId| doc.get(*u).is_some_and(|o| o.bridge.is_some());
    // A bridge of a copy comes from the source: it is changed there.
    if units
        .iter()
        .any(|u| is_bridge(u) && bridge::in_a_copy(doc, &tree, *u))
    {
        return Err(CommandError::Refused(bridge::ON_A_COPY.into()));
    }
    if let Some(kind) = units
        .iter()
        .filter(|u| !is_bridge(u))
        .find_map(|u| tree.auto_of(*u))
        .and_then(|g| Kind::of_group(&tree, g))
    {
        return Err(CommandError::Refused(texts(kind).member_placed.into()));
    }
    Ok(())
}

/// Refuses with the text `why` picks from the texts of the group's kind
/// when one of `units` is an Auto-arrange or Auto-copy group or holds
/// one.
pub(crate) fn refuse_auto_pieces(
    doc: &Document,
    units: &[ObjectId],
    why: fn(&Texts) -> &'static str,
) -> Result<(), CommandError> {
    if !crate::auto_group::pass::has_auto(doc) {
        return Ok(());
    }
    let tree = doc.tree();
    if let Some(kind) = units.iter().find_map(|u| Kind::held_by(&tree, *u)) {
        return Err(CommandError::Refused(why(texts(kind)).into()));
    }
    Ok(())
}

/// What every box of what is cut is measured with: the active document's
/// plotter's flatten tolerance and narrowest filled shape
/// (`report::min_width_mm` of its limit offset), the same the cut geometry
/// uses; the default plotter's when the plotter is unknown.
pub fn knife_of(s: &Session) -> Knife {
    knife_for(&s.profiles, &s.doc().document.job.plotter_id)
}

/// [`knife_of`] for the plotter `plotter_id` of `profiles`: its flatten
/// tolerance and narrowest filled shape, the default plotter's when the
/// plotter is unknown.
pub fn knife_for(profiles: &flatcraft_device::ProfileStore, plotter_id: &str) -> Knife {
    match profiles.plotter(plotter_id) {
        Ok(p) => knife_of_plotter(&p),
        Err(_) => Knife::default(),
    }
}

/// The knife of `plotter`: its flatten tolerance and narrowest filled shape.
pub fn knife_of_plotter(plotter: &PlotterProfile) -> Knife {
    Knife {
        tolerance_mm: plotter.flatten_tolerance_mm,
        min_width_mm: crate::report::min_width_mm(plotter.limit_offset_mm()),
    }
}

/// Fails unless `id` names an object or a group.
pub(crate) fn check_node(doc: &Document, id: ObjectId) -> Result<(), CommandError> {
    if doc.has_node(id) {
        Ok(())
    } else {
        Err(CommandError::NotFound(format!(
            "no object or group with id {}",
            id.0
        )))
    }
}

/// Fails unless `id` names an object. For commands that work on one
/// object by nature (retrace, relink); a group id gets a hint.
pub(crate) fn check_exists(doc: &Document, id: ObjectId) -> Result<(), CommandError> {
    if doc.get(id).is_some() {
        return Ok(());
    }
    if doc.group_node(id).is_some() {
        return Err(CommandError::InvalidParams(format!(
            "{} is a group; give one of its objects (document.state lists them)",
            id.0
        )));
    }
    Err(CommandError::NotFound(format!(
        "no object with id {}",
        id.0
    )))
}

pub(crate) fn object_mut(doc: &mut Document, id: ObjectId) -> Result<&mut Object, CommandError> {
    doc.get_mut(id)
        .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", id.0)))
}

/// Bounding box of what is cut of the object (its cut geometry per its cut
/// options, so stroke outlines count, and slivers thinner than
/// the knife's narrowest feature do not; see [`knife_of`]), in mat mm. Falls back to the
/// centre lines when nothing is cut; `None` if the object has no geometry.
pub fn placed_bounds(o: &Object, knife: Knife) -> Option<Rect> {
    crate::cutgeom::cut_bounds(o, knife).or_else(|| bounds(&o.placed_paths()))
}

/// The source's page frame placed on the mat (its bounding box after the
/// object's transform), or `None` when the frame is unknown. For a picture
/// that traced to nothing this is the image the person placed.
pub fn placed_frame(o: &Object) -> Option<Rect> {
    (o.frame != Rect::ZERO).then(|| {
        o.transform
            .affine(o.local_bounds)
            .transform_rect_bbox(o.frame)
    })
}

/// The box Arrange once packs or packs around: the cut geometry's box
/// ([`placed_bounds`]), or for an object without geometry (an untraced
/// picture) its placed frame ([`placed_frame`]).
///
/// It is [`centred_arrange_bounds`] moved by the centre, exactly as the
/// window's preview builds it from its cached shape, so both get the
/// same numbers to the last bit.
pub fn arrange_bounds(o: &Object, knife: Knife) -> Option<Rect> {
    let mut at_origin = crate::line_styles::shape_of(o);
    at_origin.transform.center_mm = Point::ORIGIN;
    centred_arrange_bounds(&at_origin, knife).map(|b| b + o.transform.center_mm.to_vec2())
}

/// The Arrange once box of `o` as placed with its centre at 0,0 (the
/// caller sets it). [`arrange_bounds`] and the window's shape cache both
/// use it.
pub fn centred_arrange_bounds(o: &Object, knife: Knife) -> Option<Rect> {
    placed_bounds(o, knife).or_else(|| placed_frame(o))
}

/// [`centred_arrange_bounds`] of `o` turned by a further
/// [`crate::placement::AUTO_TURN_DEG`], as Arrange once's turn leaves it:
/// the true box of the turned cut (its curves, strokes and the pieces it
/// keeps), not the swapped box. Its centre is set to 0,0 here.
/// `arrange.auto` and the window's shape cache both use it.
pub fn centred_turned_arrange_bounds(o: &Object, knife: Knife) -> Option<Rect> {
    centred_arrange_bounds_turned(o, knife, crate::placement::AUTO_TURN_DEG)
}

/// [`centred_arrange_bounds`] of `o` turned by a further `deg` degrees
/// clockwise, with its centre at 0,0: the true box of the turned cut. An
/// Auto-arrange group reads the own angle of a unit it turned with
/// `-AUTO_TURN_DEG`.
pub fn centred_arrange_bounds_turned(o: &Object, knife: Knife, deg: f64) -> Option<Rect> {
    let mut turned = crate::line_styles::shape_of(o);
    turned.transform.center_mm = Point::ORIGIN;
    turned.transform.rotation_deg = normalize_deg(o.transform.rotation_deg + deg);
    centred_arrange_bounds(&turned, knife)
}

/// Bounding box of the placed geometry, or the transform centre as a point
/// when the object has no geometry.
pub(crate) fn placed_bounds_or_center(o: &Object, knife: Knife) -> Rect {
    placed_bounds(o, knife)
        .unwrap_or_else(|| Rect::from_points(o.transform.center_mm, o.transform.center_mm))
}

/// How far a box may reach over each edge of the cutting area and still
/// count as inside, mm (float noise; far below the plotter step of
/// 0.05 mm). The planner uses the same, and so does the fit of a frame
/// ([`crate::placement::FRAME_FIT_MM`]).
pub const AREA_SLACK_MM: f64 = flatcraft_path::plan::AREA_SLACK_MM;

/// True if `r` lies inside `area`, with a little slack for float noise.
/// The window's out-of-area count uses it too, so both always agree.
pub fn inside(r: Rect, area: Rect) -> bool {
    const SLACK: f64 = AREA_SLACK_MM;
    r.x0 >= area.x0 - SLACK
        && r.y0 >= area.y0 - SLACK
        && r.x1 <= area.x1 + SLACK
        && r.y1 <= area.y1 + SLACK
}

pub(crate) fn translate(o: &mut Object, d: Vec2) {
    o.transform.center_mm += d;
}

/// Degrees in [0, 360), never -0 (a mirror of 0 degrees).
pub(crate) fn normalize_deg(deg: f64) -> f64 {
    let r = deg.rem_euclid(360.0);
    if r >= 360.0 || r == 0.0 { 0.0 } else { r }
}

/// The cutting area of the active document's plotter and media (the
/// plotter's first mat when the document's mat is gone, see
/// [`effective_media`]). On a roll it is the limit area: the job's roll
/// width by the longest feed (see [`crate::roll`]). Placement and the
/// "outside the cutting area" checks use it.
pub(crate) fn cutting_area(s: &Session) -> Result<Rect, CommandError> {
    let job = &s.doc().document.job;
    let plotter = s.plan_plotter()?;
    let (media, _) = effective_media(&plotter, job)?;
    area_of(&plotter, media, job.roll_width_mm)
}

/// The cutting area of `media`, the mat of `plotter` a job uses. Refused with
/// the reason when its values leave no room to cut; the other mats of the
/// plotter are not looked at.
pub(crate) fn area_of(
    plotter: &PlotterProfile,
    media: &flatcraft_device::Media,
    roll_width_mm: Option<f64>,
) -> Result<Rect, CommandError> {
    media.validate_lined_up().map_err(|e| {
        CommandError::Refused(format!("'{}' cannot be used: {}.", media.name, e.reason))
    })?;
    plotter
        .cutting_area_for(&media.id, roll_width_mm)
        .ok_or_else(|| CommandError::Failed("the mat has no cutting area".into()))
}

/// The [`cutting_area`] an object has to lie in to be cut: `None` where only
/// the size of the job counts ([`crate::start::only_size_counts`]). On a mat
/// without room it is empty, so everything is outside.
pub(crate) fn area_to_stay_in(s: &Session) -> Option<Rect> {
    let job = &s.doc().document.job;
    let plotter = s.plan_plotter().ok()?;
    if crate::start::only_size_counts(&plotter, job) {
        return None;
    }
    let (media, _) = effective_media(&plotter, job).ok()?;
    plotter.cutting_area_for(&media.id, job.roll_width_mm)
}

/// True when the active document's media is a roll.
pub(crate) fn on_roll(s: &Session) -> bool {
    let job = &s.doc().document.job;
    s.plan_plotter()
        .ok()
        .and_then(|p| effective_media(&p, job).ok().map(|(m, _)| m.is_roll()))
        .unwrap_or(false)
}

/// The used area: on a roll the part of [`cutting_area`] the design takes
/// (see [`crate::roll::used_area`]), on a mat the cutting area itself.
/// What is shown, planned and centred on.
pub(crate) fn used_area(s: &mut Session) -> Result<Rect, CommandError> {
    let limit = cutting_area(s)?;
    if !on_roll(s) {
        return Ok(limit);
    }
    let reach = crate::roll::weed_reach(&s.doc().document.job);
    Ok(crate::roll::used_area(
        limit,
        design_bottom(s).map(|b| b + reach),
    ))
}

/// On a roll, moves object `id` down so its top is not above the roll's
/// top edge: something new centred on a short used length can be taller
/// than it.
pub(crate) fn onto_roll(s: &mut Session, id: ObjectId) {
    if !on_roll(s) {
        return;
    }
    let Ok(limit) = cutting_area(s) else {
        return;
    };
    let knife = knife_of(s);
    let doc = &mut s.doc_mut().document;
    let Some(o) = doc.objects.iter_mut().find(|o| o.id == id) else {
        return;
    };
    if let Some(b) = placed_bounds(o, knife)
        && b.y0 < limit.y0
    {
        translate(o, Vec2::new(0.0, limit.y0 - b.y0));
    }
}

/// The lowest point of the visible objects that are cut or drawn (not the
/// ones waiting under a full Auto group).
pub(crate) fn design_bottom(s: &mut Session) -> Option<f64> {
    let knife = knife_of(s);
    design_bottom_with(s, knife)
}

/// [`design_bottom`] with the knife `knife` (see [`knife_of`]).
pub(crate) fn design_bottom_with(s: &mut Session, knife: Knife) -> Option<f64> {
    let bounds = s.doc_mut().placed_bounds_all(knife);
    let doc = &s.doc().document;
    let waiting = doc.overflow_leaves();
    crate::roll::design_bottom(
        doc.objects
            .iter()
            .zip(bounds)
            .filter(|(o, _)| crate::roll::counts(o, &waiting))
            .filter_map(|(_, b)| b),
    )
}

/// The mat a job uses: the document's mat, or the plotter's first mat when
/// the plotter no longer lists it (hidden or deleted), with the warning
/// that says so.
pub fn effective_media<'a>(
    plotter: &'a PlotterProfile,
    job: &JobSettings,
) -> Result<(&'a Media, Option<String>), CommandError> {
    let (media, fell_back) = plotter.media_or_first(&job.media_id).ok_or_else(|| {
        CommandError::NotFound(format!(
            "media '{}' is not defined for plotter '{}', and the plotter has no mat",
            job.media_id, job.plotter_id
        ))
    })?;
    let warning = fell_back.then(|| {
        format!(
            "The mat '{}' is not available on this plotter (hidden or deleted), so FlatCraft uses '{}'. Pick a mat in the job settings.",
            job.media_id, media.name
        )
    });
    Ok((media, warning))
}

pub(crate) fn profile_error(e: ProfileError) -> CommandError {
    match e {
        ProfileError::UnknownPreset { id } => {
            CommandError::NotFound(format!("no plotter preset with id '{id}'"))
        }
        other => CommandError::Failed(profile_problem_text(&other)),
    }
}

/// The text of a profile error for people. A user preset with a bad value
/// can be repaired in Machines, so its text says so; a built-in
/// preset cannot be edited there.
pub fn profile_problem_text(e: &ProfileError) -> String {
    match e {
        ProfileError::Invalid { id, .. } if !flatcraft_device::presets::is_system(id) => {
            format!("{e}. Fix it in Machines, under Presets.")
        }
        other => other.to_string(),
    }
}

pub(crate) fn rect_json(r: Rect) -> serde_json::Value {
    serde_json::json!({ "x0": r.x0, "y0": r.y0, "x1": r.x1, "y1": r.y1 })
}

pub(crate) fn point_arr(p: Point) -> serde_json::Value {
    serde_json::json!([p.x, p.y])
}

pub(crate) fn ids_json(ids: &[ObjectId]) -> serde_json::Value {
    serde_json::Value::Array(ids.iter().map(|i| i.0.into()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invalid(id: &str) -> ProfileError {
        ProfileError::Invalid {
            id: id.into(),
            reason: "bad".into(),
        }
    }

    #[test]
    fn only_user_presets_point_to_machines() {
        let user = profile_error(invalid("my-cameo")).to_string();
        assert!(
            user.ends_with("Fix it in Machines, under Presets."),
            "{user}"
        );
        for id in ["file-output-gpgl-cameo2", "silhouette-cameo-2"] {
            let built_in = profile_error(invalid(id)).to_string();
            assert!(!built_in.contains("in Machines"), "{built_in}");
        }
    }
}
