//! Projections: a live copy of an object (or a group) in another step.
//!
//! A projection follows its original: the shape (after the original's own
//! shape edits, outline and text layout), the place, the turn, the mirror
//! and the size. Its own are its name, visibility, Cut switch, cut options,
//! Keep, its own shape edits on top of the original's shape, and for a
//! text its own "Draw as". Its transform is only ever written here: every
//! move, turn, flip or scale given a projection acts on its original
//! instead ([`crate::offset::links::redirect`]).
//!
//! After every command that changes a document, [`follow`] brings every
//! projection up to date, in this order:
//!
//! - A projected group whose original group is gone (deleted, ungrouped)
//!   or is in the group's own step becomes a plain group; its members stay
//!   projections one by one.
//! - A projected group whose original group is there keeps one member
//!   projection per member of the original group: a new member gets one,
//!   and the projection of a member that left or was deleted is removed. A
//!   member projection the person deleted, moved out or detached unlinks
//!   the projected group instead (it becomes a plain group).
//! - A projection whose original is gone, or is in the projection's own
//!   step, or a second projection of one original in one step, becomes a
//!   plain object where it is ([`Projected::plain`]).
//! - Every other projection takes its original's shape and place.
//!
//! A command that changes nothing must leave every projection exactly as
//! it was, or it records an undo step for nothing: the geometry is shared
//! (one `Arc`) and written only when it is not the original's already, and
//! the transform is a pure function of the original's.

use std::collections::BTreeSet;
use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId, Projection, Source, StepId};
use flatcraft_core::handwriting::Handwriting;
use flatcraft_core::nodes::GroupNode;
use flatcraft_core::text::Text;
use flatcraft_core::transform::Transform;
use flatcraft_import::text::library::{FontLibrary, Lookup};
use kurbo::{Affine, Vec2};

use crate::shapes::Reset;
use crate::shapes::view::base_now;

/// Refused: a projection in an Auto-arrange or Auto-copy group.
pub const ARRANGED: &str =
    "A projection follows its original's place, so it cannot be arranged. Detach it first.";

/// Refused: a projection given to `object.text_to_paths`. It takes its
/// shape from its original, so it would be a text or shape again at once.
pub const TO_PATHS: &str = "A projection follows its original's shape, so it cannot be converted to paths. Convert the original, or detach the projection from it first.";

/// Refused: a bridge given to `object.project`.
pub const BRIDGE: &str = "A bridge holds the objects of its own step, so it cannot be projected. Add a bridge in the other step instead.";

/// The reply key that lists the projections that became plain objects.
pub const BECAME_PLAIN_KEY: &str = "became_plain";

/// How many original links a chain of projections may have before it is
/// taken as broken (a hand-edited file).
const MAX_CHAIN: usize = 16;

/// What the follow pass did that the command's caller should hear of.
#[derive(Debug, Default)]
pub struct Projected {
    /// The projections that are plain objects now, in document order.
    pub plain: Vec<ObjectId>,
    /// The projections whose own shape edits were not all found again on
    /// their original's new shape.
    pub resets: Vec<(ObjectId, Reset)>,
    /// True when the pass wrote anything: a projection took a new shape
    /// or place, became plain, or a projected group changed. What links
    /// to a projection (an outline of it) then has to follow again.
    pub changed: bool,
}

impl Projected {
    /// Adds `other`'s findings after this one's, each object once.
    pub fn merge(&mut self, other: Projected) {
        for id in other.plain {
            if !self.plain.contains(&id) {
                self.plain.push(id);
            }
        }
        self.resets.extend(other.resets);
        self.changed |= other.changed;
    }
}

/// The toast for `n` projections that became plain objects.
pub fn became_plain_text(n: usize) -> String {
    if n == 1 {
        "1 projection became a plain object".into()
    } else {
        format!("{n} projections became plain objects")
    }
}

/// True when `doc` holds a projection (an object or a group).
pub fn has_projections(doc: &Document) -> bool {
    doc.objects.iter().any(|o| o.projection.is_some())
        || doc.groups.iter().any(|g| g.projection.is_some())
}

/// The original `id` follows: itself when it is no projection, else the
/// end of its chain of originals. `None` when that original is gone.
pub fn original(doc: &Document, id: ObjectId) -> Option<ObjectId> {
    let mut at = id;
    for _ in 0..MAX_CHAIN {
        let o = doc.get(at)?;
        match o.projection {
            Some(p) => at = p.source,
            None => return Some(at),
        }
    }
    None
}

/// [`original`] for a group node: the group a projected group follows, or
/// itself.
pub fn original_group(doc: &Document, id: ObjectId) -> Option<ObjectId> {
    let mut at = id;
    for _ in 0..MAX_CHAIN {
        let g = doc.group_node(at)?;
        match g.projection {
            Some(p) => at = p.source,
            None => return Some(at),
        }
    }
    None
}

/// What changes when a command is given `id`: its original when it is a
/// projection whose original is there, else `id` itself.
pub fn redirect_one(doc: &Document, id: ObjectId) -> ObjectId {
    match doc.get(id) {
        Some(o) if o.projection.is_some() => original(doc, id).unwrap_or(id),
        _ => id,
    }
}

/// The projection of object `source` in `step`, if there is one.
pub fn projection_in(doc: &Document, source: ObjectId, step: StepId) -> Option<ObjectId> {
    doc.objects
        .iter()
        .find(|o| o.step == step && o.projection.is_some_and(|p| p.source == source))
        .map(|o| o.id)
}

/// The step of a group: the step of its first object, `None` for a group
/// without objects.
pub fn group_step(doc: &Document, group: ObjectId) -> Option<StepId> {
    let tree = doc.tree();
    let first = tree.leaves_of(group).into_iter().next()?;
    doc.get(first).map(|o| o.step)
}

/// The projected group of `source` (a group) in `step`, if there is one.
pub fn group_projection_in(doc: &Document, source: ObjectId, step: StepId) -> Option<ObjectId> {
    doc.groups
        .iter()
        .filter(|g| g.projection.is_some_and(|p| p.source == source))
        .map(|g| g.id)
        .find(|g| group_step(doc, *g) == Some(step))
}

/// Adds a projection of object `source` (an original, not a projection)
/// in `step`, inside group `parent`, at the end of the document. It takes
/// every property of its original but its link to a file, its set of
/// linked copies, the outline and bridge settings (it follows the shape,
/// it is no outline) and its shape edits (its original's are in the shape
/// already). [`follow`] gives it its shape and place. `None` when there is
/// no such object.
pub fn add(
    doc: &mut Document,
    source: ObjectId,
    step: StepId,
    parent: Option<ObjectId>,
) -> Option<ObjectId> {
    let mut o = doc.get(source)?.clone();
    o.id = doc.take_id();
    o.step = step;
    o.parent = parent;
    o.projection = Some(Projection { source });
    o.link = None;
    o.link_group = None;
    o.offset = None;
    o.bridge = None;
    o.shapes = None;
    o.cut_alone = false;
    // Its own styles start as its original's, keyed on its own base: the
    // original's written geometry.
    o.line_styles = crate::line_styles::for_projection(doc.get(source)?);
    let id = o.id;
    doc.objects.push(o);
    Some(id)
}

/// Adds a projected group of group `source` in `step`, inside group
/// `parent`, with a projection of every member (an existing projection of
/// a member in `step` joins it instead). Returns the new group's id.
pub fn add_group(
    doc: &mut Document,
    source: ObjectId,
    step: StepId,
    parent: Option<ObjectId>,
) -> Option<ObjectId> {
    let src = doc.group_node(source)?.clone();
    let id = doc.take_id();
    doc.groups.push(GroupNode {
        id,
        name: src.name.clone(),
        parent,
        rotation_deg: src.rotation_deg,
        auto_arrange: None,
        projection: Some(Projection { source }),
    });
    sync_group(doc, id, source, step);
    Some(id)
}

/// Makes object `id` a plain object where it is. A projection of a linked
/// outline gets its local mm moved to the origin of its cache SVG, as a
/// detached outline does. Returns true when it was a projection.
pub fn make_plain(doc: &mut Document, id: ObjectId) -> bool {
    let Some(o) = doc.get_mut(id) else {
        return false;
    };
    if o.projection.take().is_none() {
        return false;
    }
    let outline =
        matches!(&o.source, Source::Svg { name, .. } if name == crate::offset::SOURCE_NAME);
    if outline && o.shapes.is_none() && o.text.is_none() {
        crate::offset::object::rebase(o);
    }
    true
}

/// What [`update`] may write of a projection, to tell whether it did.
fn shape_and_place(
    o: &Object,
) -> (
    *const Vec<flatcraft_core::geometry::CutPath>,
    Transform,
    kurbo::Rect,
    Option<Text>,
    Option<Handwriting>,
) {
    (
        std::sync::Arc::as_ptr(&o.geometry),
        o.transform,
        o.local_bounds,
        o.text.clone(),
        o.handwriting.clone(),
    )
}

/// Runs the projection pass and the linked outline pass in turn until
/// neither has anything left to follow, so a chain (an outline of a
/// projection of an outline) catches up in one command. Bounded, so a
/// broken document cannot loop. Returns the projection findings and the
/// outlines that became plain shapes.
pub fn follow_chain(
    doc: &mut Document,
    before: Option<&Document>,
    fonts: Option<&FontLibrary>,
) -> (Projected, Vec<ObjectId>) {
    let mut projected = follow_with(doc, before, fonts);
    let mut detached: Vec<ObjectId> = Vec::new();
    let mut rounds = 0;
    loop {
        for id in crate::offset::follow::follow(doc).detached {
            if !detached.contains(&id) {
                detached.push(id);
            }
        }
        let again = follow_with(doc, before, fonts);
        let changed = again.changed;
        projected.merge(again);
        rounds += 1;
        if !changed || rounds >= MAX_CHAIN {
            break;
        }
    }
    (projected, detached)
}

/// [`follow`] with the fonts texts are set in, so a text projection with
/// its own "Draw as" is set again when its original's words change, and
/// the document as it was before the command (`before`), so a projected
/// group the person changed by hand is told from one whose original
/// changed. Without fonts such a projection keeps its last shape and only
/// moves.
pub fn follow_with(
    doc: &mut Document,
    before: Option<&Document>,
    fonts: Option<&FontLibrary>,
) -> Projected {
    let mut out = Projected::default();
    if !has_projections(doc) {
        return out;
    }
    let groups_before = (doc.groups.clone(), doc.objects.len());
    groups(doc, before);
    out.changed |= groups_before.0 != doc.groups || groups_before.1 != doc.objects.len();
    let mut seen: BTreeSet<(ObjectId, StepId)> = BTreeSet::new();
    // Members of Move lines that landed in their original's step and gave
    // their lines back to it.
    let mut folded: Vec<ObjectId> = Vec::new();
    for i in 0..doc.objects.len() {
        let Some(p) = doc.objects[i].projection else {
            continue;
        };
        let id = doc.objects[i].id;
        let step = doc.objects[i].step;
        let source = original(doc, p.source).filter(|s| *s != id);
        let source = source
            .and_then(|s| doc.get(s))
            .filter(|s| s.step != step)
            .map(|s| s.id);
        let Some(source) = source.filter(|s| seen.insert((*s, step))) else {
            if let Some(o) = original(doc, p.source).filter(|s| *s != id)
                && doc.get(o).is_some_and(|o| o.step == step)
                && crate::line_styles::fold_back(doc, id, o)
            {
                folded.push(id);
                out.changed = true;
                continue;
            }
            // A member that cuts only lines moved out of its original
            // (object style None) goes with its original: as a plain
            // object it would cut those lines of an object that is gone.
            if original(doc, p.source).is_none()
                && doc.objects[i].line_style == flatcraft_core::line_style::LineStyle::None
            {
                folded.push(id);
                out.changed = true;
                continue;
            }
            make_plain(doc, id);
            out.plain.push(id);
            out.changed = true;
            continue;
        };
        if p.source != source {
            doc.objects[i].projection = Some(Projection { source });
        }
        // A projection is no linked copy: its shape is its original's,
        // and its cut options, Keep and shape edits are its own.
        doc.objects[i].link_group = None;
        let Some(src) = doc.get(source).cloned() else {
            continue;
        };
        // Only the original's shape edits changed: its base is the one it
        // had before the command, so the projection's line styles are
        // carried ring by ring. A new base (a retrace, a reload) finds
        // them again by place.
        let carry = before
            .and_then(|b| b.get(source))
            .is_some_and(|old| Arc::ptr_eq(&base_now(old), &base_now(&src)));
        let was = shape_and_place(&doc.objects[i]);
        let reset = update(&mut doc.objects[i], &src, fonts, carry);
        out.changed |= was != shape_and_place(&doc.objects[i]);
        if let Some(reset) = reset {
            out.resets.push((id, reset));
        }
    }
    for id in folded {
        doc.remove(id);
    }
    out
}

/// Brings every projection of `doc` up to date with its original (see the
/// module doc), without fonts and without the document before.
pub fn follow(doc: &mut Document) -> Projected {
    follow_with(doc, None, None)
}

/// After the group tree was made sound: a projected group whose original
/// group is gone (it dissolved) is a plain group.
pub fn unlink_lost_groups(doc: &mut Document) {
    let ids: BTreeSet<ObjectId> = doc.groups.iter().map(|g| g.id).collect();
    for g in &mut doc.groups {
        if g.projection.is_some_and(|p| !ids.contains(&p.source)) {
            g.projection = None;
        }
    }
}

/// Lists `plain` in the reply `reply` under [`BECAME_PLAIN_KEY`]. Nothing
/// when it is empty or the reply is not an object.
pub fn add_to_reply(reply: &mut serde_json::Value, plain: &[ObjectId]) {
    if plain.is_empty() {
        return;
    }
    if let serde_json::Value::Object(map) = reply {
        let ids: Vec<u64> = plain.iter().map(|id| id.0).collect();
        map.insert(BECAME_PLAIN_KEY.into(), serde_json::json!(ids));
    }
}

/// The projected groups, before the objects (see the module doc).
fn groups(doc: &mut Document, before: Option<&Document>) {
    if !doc.groups.iter().any(|g| g.projection.is_some()) {
        return;
    }
    // New projected groups (of nested groups) are added at the end and
    // synced when the loop reaches them.
    let mut i = 0;
    while i < doc.groups.len() {
        let g = doc.groups[i].clone();
        i += 1;
        let Some(p) = g.projection else {
            continue;
        };
        let source = original_group(doc, p.source).filter(|s| *s != g.id);
        let step = group_step(doc, g.id);
        let source_step = source.and_then(|s| group_step(doc, s));
        let lost = match (source, step, source_step) {
            (None, _, _) => true,
            // A source group without objects: it was deleted whole.
            (Some(_), _, None) => true,
            (Some(_), Some(a), Some(b)) => a == b,
            (Some(_), None, Some(_)) => false,
        };
        let changed_by_hand = before.is_some_and(|b| member_lost(b, doc, g.id));
        let (Some(source), false, false) = (source, lost, changed_by_hand) else {
            if let Some(n) = doc.group_node_mut(g.id) {
                n.projection = None;
            }
            continue;
        };
        if p.source != source
            && let Some(n) = doc.group_node_mut(g.id)
        {
            n.projection = Some(Projection { source });
        }
        let Some(step) = step else {
            continue;
        };
        if let Some(r) = doc.group_node(source).map(|s| s.rotation_deg)
            && let Some(n) = doc.group_node_mut(g.id)
        {
            n.rotation_deg = r;
        }
        sync_group(doc, g.id, source, step);
    }
}

/// True when a member projection of projected group `g` in `before`
/// (whose original is still a member of the original group) is no member
/// projection of it now: the person deleted it, moved it out or detached
/// it.
fn member_lost(before: &Document, doc: &Document, g: ObjectId) -> bool {
    let Some(source) = doc
        .group_node(g)
        .and_then(|n| n.projection)
        .map(|p| p.source)
    else {
        return false;
    };
    before
        .objects
        .iter()
        .filter(|o| o.parent == Some(g))
        .filter_map(|o| Some((o.id, o.projection?.source)))
        .any(|(id, src)| {
            let still_member = doc.get(src).is_some_and(|s| s.parent == Some(source));
            let now = doc.get(id);
            still_member && !now.is_some_and(|o| o.parent == Some(g) && o.projection.is_some())
        })
}

/// Gives projected group `pg` (in `step`) one member projection per
/// member of group `source`, and removes the projections of objects and
/// groups that are no members of `source` any more.
fn sync_group(doc: &mut Document, pg: ObjectId, source: ObjectId, step: StepId) {
    let source_objects: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.parent == Some(source) && o.step != step)
        .map(|o| o.id)
        .collect();
    let source_groups: Vec<ObjectId> = doc
        .groups
        .iter()
        .filter(|g| g.parent == Some(source))
        .map(|g| g.id)
        .collect();
    let deleted_member = |doc: &Document, src: ObjectId| doc.get(src).is_none();
    let has_members = !source_objects.is_empty() || !source_groups.is_empty();
    // Member projections of what left the original group go; so do those
    // of deleted members while the group still has members (a group
    // deleted whole turns its projections plain instead).
    let gone: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.parent == Some(pg))
        .filter_map(|o| Some((o.id, o.projection?.source)))
        .filter(|(_, src)| {
            !source_objects.contains(src) && (!deleted_member(doc, *src) || has_members)
        })
        .map(|(id, _)| id)
        .collect();
    for id in gone {
        doc.remove(id);
    }
    let gone_groups: Vec<ObjectId> = doc
        .groups
        .iter()
        .filter(|g| g.parent == Some(pg))
        .filter_map(|g| Some((g.id, g.projection?.source)))
        .filter(|(_, src)| doc.group_node(*src).is_some() && !source_groups.contains(src))
        .map(|(id, _)| id)
        .collect();
    for g in gone_groups {
        remove_subtree(doc, g);
    }
    for src in source_objects {
        let here = doc
            .objects
            .iter()
            .any(|o| o.parent == Some(pg) && o.projection.is_some_and(|p| p.source == src));
        if here {
            continue;
        }
        match projection_in(doc, src, step) {
            Some(existing) => doc.set_parent(existing, Some(pg)),
            None => {
                add(doc, src, step, Some(pg));
            }
        }
    }
    for src in source_groups {
        let here = doc
            .groups
            .iter()
            .any(|g| g.parent == Some(pg) && g.projection.is_some_and(|p| p.source == src));
        if !here {
            add_group(doc, src, step, Some(pg));
        }
    }
}

/// Removes group `g` with every group and object in it.
fn remove_subtree(doc: &mut Document, g: ObjectId) {
    let tree = doc.tree();
    let inner: BTreeSet<ObjectId> = doc
        .groups
        .iter()
        .filter(|n| tree.within(n.id, g))
        .map(|n| n.id)
        .collect();
    doc.objects
        .retain(|o| !o.parent.is_some_and(|p| inner.contains(&p)));
    doc.groups.retain(|n| !inner.contains(&n.id));
}

/// The text inputs of a text that make its layout, apart from "Draw as":
/// the same for two texts whose letters lie in the same places.
fn same_words(a: &Text, b: &Text) -> bool {
    a.string == b.string
        && a.font == b.font
        && a.size_mm == b.size_mm
        && a.letter_spacing_mm == b.letter_spacing_mm
        && a.line_spacing == b.line_spacing
        && a.align == b.align
        && a.join_letters == b.join_letters
        && a.trim == b.trim
}

/// Gives projection `o` the shape and place of its original `src`. Its
/// own shape edits are found again on a new shape of the original, as a
/// reload finds them; `Some` when some were not. Its line styles are its
/// own and never copied; with `carry` they are carried to the new shape
/// ring by ring ([`crate::line_styles::carry`]).
fn update(o: &mut Object, src: &Object, fonts: Option<&FontLibrary>, carry: bool) -> Option<Reset> {
    let own_draw = match (&src.text, &o.text) {
        (Some(s), Some(t)) if s.draw != t.draw => Some(t.draw),
        _ => None,
    };
    if let (Some(draw), Some(text)) = (own_draw, &src.text) {
        own_layout(o, src, text, draw, fonts);
        place(o, src);
        return None;
    }
    if o.source != src.source {
        o.source = src.source.clone();
    }
    if o.text != src.text {
        o.text = src.text.clone();
    }
    if o.basic_shape != src.basic_shape {
        o.basic_shape = src.basic_shape.clone();
    }
    if o.test_pattern != src.test_pattern {
        o.test_pattern = src.test_pattern.clone();
    }
    if o.handwriting != src.handwriting {
        o.handwriting = src.handwriting.clone();
    }
    let mut reset = None;
    let old_base = base_now(o);
    if o.shapes.is_none() {
        if !Arc::ptr_eq(&o.geometry, &src.geometry) {
            o.geometry = src.geometry.clone();
        }
        o.local_bounds = src.local_bounds;
        o.frame = src.frame;
    } else if !Arc::ptr_eq(&old_base, &src.geometry) {
        o.geometry = src.geometry.clone();
        o.local_bounds = src.local_bounds;
        o.frame = src.frame;
        reset = crate::shapes::rebuild(o);
    }
    if carry {
        crate::line_styles::carry(&old_base, &src.geometry, o);
    }
    place(o, src);
    reset
}

/// Sets text projection `o` in its own "Draw as" `draw` with the words
/// and settings of its original's text `text`, when its own layout is not
/// of those words yet. Keeps its last shape when the font is not there.
fn own_layout(
    o: &mut Object,
    src: &Object,
    text: &Text,
    draw: flatcraft_core::text::Draw,
    fonts: Option<&FontLibrary>,
) {
    let fresh = o.text.as_ref().is_some_and(|t| {
        same_words(t, text) && !std::sync::Arc::ptr_eq(&o.geometry, &src.geometry)
    });
    if fresh {
        return;
    }
    let Some(Lookup::Found(face)) = fonts.map(|lib| lib.try_find(&text.font)) else {
        return;
    };
    let mut t = text.clone();
    t.draw = draw;
    // The text is placed afterwards; build only needs a sound transform.
    let _ = crate::text::build(o, t, &face);
}

/// Where the layout's 0,0 of `o` lies in its local mm: the baseline of a
/// text, the origin for anything else.
fn baseline(o: &Object) -> Vec2 {
    o.text
        .as_ref()
        .map_or(Vec2::ZERO, |t| Vec2::new(t.baseline[0], t.baseline[1]))
}

/// Places `o` where its original `src` is: the same turn, mirror and
/// scale, and its local mm (from the layout's 0,0 of a text) on the mat
/// where the original's are. With the same box and baseline that is the
/// original's transform itself, bit for bit.
fn place(o: &mut Object, src: &Object) {
    let (ob, sb) = (baseline(o), baseline(src));
    if o.local_bounds == src.local_bounds && ob == sb {
        if o.transform != src.transform {
            o.transform = src.transform;
        }
        return;
    }
    let m = src.transform.affine(src.local_bounds) * Affine::translate(sb - ob);
    let t = Transform {
        center_mm: m * o.local_bounds.center(),
        ..src.transform
    };
    if o.transform != t {
        o.transform = t;
    }
}
