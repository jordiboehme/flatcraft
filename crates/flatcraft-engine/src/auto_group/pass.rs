//! The arrange pass: after every change of a document, the Auto-arrange
//! groups whose input changed arrange their members again, in the same
//! undo step.
//!
//! [`run`] compares the document before and after the change. A group
//! whose objects all moved alike takes its frame along; a unit the group
//! turned turns back when it left the group or may not stay turned; then
//! every affected group arranges once, the directly changed ones first.
//! Arranging an arranged group again changes nothing, bit for bit: a unit
//! closer than [`PLACE_EPS_MM`] to its place does not move.
//!
//! Units mm, mat coordinates (x right, y down).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use flatcraft_core::auto_arrange::{AutoArrange, Layout};
use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::nodes::Tree;
use kurbo::{Rect, Size, Vec2};

use super::layout::{self, Member};
use crate::commands::arrange::{moving, turn_unit};
use crate::commands::{
    arrange_bounds, centred_arrange_bounds, centred_arrange_bounds_turned, translate,
};
use crate::cutgeom::Knife;
use crate::offset::links::outline_sources;
use crate::placement::{self, AUTO_TURN_DEG};

/// What arranging one group did: its places (by unit id, the boxes as
/// placed), the units it turned now, and the overflow units.
pub type GroupArranged = layout::Arranged<ObjectId>;

/// A unit whose box is this close to its place is not moved (float noise).
pub const PLACE_EPS_MM: f64 = 1e-7;

/// How far the moves of a group's objects may differ and still count as
/// one move of the whole group, per coordinate, mm.
const FOLLOW_EPS_MM: f64 = 1e-9;

/// One unit of an Auto-arrange group: its key (its first child), every
/// child of the group it covers (an outline joined with its source covers
/// both children), and all its objects.
#[derive(Debug, Clone, PartialEq)]
pub struct Unit {
    pub key: ObjectId,
    pub children: Vec<ObjectId>,
    pub objects: Vec<ObjectId>,
}

/// The units of Auto-arrange group `g`, in group order (`Tree::children`):
/// a nested plain group is one unit; a linked outline whose sources all
/// lie in `g` joins its sources' unit (by the outline's box); an outline
/// with a source outside `g` is no unit (it follows).
/// `turned` and `overflow` store every child of a unit (`Unit::children`),
/// not only its key, so an overflowing outline is left out of the cut with
/// its source, and `overflow_leaves` finds every object.
pub fn units(doc: &Document, g: ObjectId) -> Vec<Unit> {
    units_in(doc, &doc.tree(), g)
}

/// [`units`] with the tree of `doc` already built.
fn units_in(doc: &Document, tree: &Tree, g: ObjectId) -> Vec<Unit> {
    let children = tree.children(Some(g));
    let mut child_of: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    for c in &children {
        for leaf in tree.leaves_of(*c) {
            child_of.insert(leaf, *c);
        }
    }
    // Outlines in `g`: those whose sources all lie in `g` join them, the
    // others follow a source outside and belong to no unit.
    let (joining, following): (Vec<_>, Vec<_>) = outline_sources(doc)
        .into_iter()
        .filter(|(outline, _)| child_of.contains_key(outline))
        .partition(|(_, sources)| sources.iter().all(|s| child_of.contains_key(s)));
    let following: BTreeSet<ObjectId> = following.into_iter().map(|(o, _)| o).collect();
    let order: Vec<ObjectId> = tree
        .leaves_of(g)
        .into_iter()
        .filter(|l| !following.contains(l))
        .collect();
    let mut keys: Vec<ObjectId> = order.iter().map(|l| child_of[l]).collect();
    placement::join_outlines(&mut keys, &mut Vec::new(), &order, &joining);
    // The joined key of each child, from its first object.
    let mut key_of_child: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
    for (leaf, key) in order.iter().zip(&keys) {
        key_of_child.entry(child_of[leaf]).or_insert(*key);
    }
    let mut out: Vec<Unit> = Vec::new();
    let mut unit_at: BTreeMap<ObjectId, usize> = BTreeMap::new();
    for c in &children {
        let Some(k) = key_of_child.get(c) else {
            continue;
        };
        match unit_at.get(k) {
            Some(&i) => out[i].children.push(*c),
            None => {
                unit_at.insert(*k, out.len());
                out.push(Unit {
                    key: *c,
                    children: vec![*c],
                    objects: Vec::new(),
                });
            }
        }
    }
    for (leaf, key) in order.iter().zip(&keys) {
        if let Some(&i) = unit_at.get(key) {
            out[i].objects.push(*leaf);
        }
    }
    out
}

/// What arranging `g` needs that does not depend on its frame: the members
/// (sizes at the own angle) and the obstacles. Worked out once per window
/// drag; `layout::arrange` then runs per frame of the drag.
pub struct Prepared {
    pub members: Vec<layout::Member<ObjectId>>,
    pub obstacles: Vec<Rect>,
}

/// The settings of Auto-arrange group `g`, `None` for any other id.
fn settings_of(doc: &Document, g: ObjectId) -> Option<&AutoArrange> {
    doc.group_node(g).and_then(|n| n.auto_arrange.as_ref())
}

/// The [`Prepared`] input of `g`: its members in group order (hidden
/// units and units without a box left out) and its obstacles.
pub fn prepare(doc: &Document, g: ObjectId, knife: Knife) -> Prepared {
    let tree = doc.tree();
    let units = units_in(doc, &tree, g);
    prepare_units(doc, &tree, g, &units, knife)
}

/// [`prepare`] for the units of `g`, already worked out.
fn prepare_units(
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
    units: &[Unit],
    knife: Knife,
) -> Prepared {
    let turned: BTreeSet<ObjectId> = settings_of(doc, g)
        .map(|a| a.turned.iter().copied().collect())
        .unwrap_or_default();
    let members = units
        .iter()
        .filter_map(|u| member(doc, u, is_turned(u, &turned), knife))
        .collect();
    Prepared {
        members,
        obstacles: obstacles_in(doc, tree, g, knife),
    }
}

/// True when the group turned unit `u` (one of its children is listed).
fn is_turned(u: &Unit, turned: &BTreeSet<ObjectId>) -> bool {
    u.children.iter().any(|c| turned.contains(c))
}

/// The objects of a unit that count for its box: the visible ones. `None`
/// when none is visible (a hidden unit takes no place).
fn counted<'a>(doc: &'a Document, objects: &[ObjectId]) -> Option<Vec<&'a Object>> {
    let shown: Vec<&Object> = objects
        .iter()
        .filter_map(|id| doc.get(*id))
        .filter(|o| o.visible)
        .collect();
    (!shown.is_empty()).then_some(shown)
}

/// The box of the unit with `objects` now: the union of its visible
/// objects' boxes. `None` when it is hidden, or one of them has no box.
fn unit_box(doc: &Document, objects: &[ObjectId], knife: Knife) -> Option<Rect> {
    counted(doc, objects)?
        .into_iter()
        .map(|o| arrange_bounds(o, knife))
        .reduce(|a, b| a.zip(b).map(|(a, b)| a.union(b)))
        .flatten()
}

/// The layout member of unit `u`: its size at its own angle and, when it
/// may turn, its size turned by 90 degrees from there. `turned` says the
/// group turned it, so its own angle is a quarter turn back from now.
/// `None` for a hidden unit or one without a box.
fn member(doc: &Document, u: &Unit, turned: bool, knife: Knife) -> Option<Member<ObjectId>> {
    let shown = counted(doc, &u.objects)?;
    // A test pattern is always cut the right way round.
    let may_turn = u
        .objects
        .iter()
        .filter_map(|id| doc.get(*id))
        .all(|o| o.test_pattern.is_none());
    // The box now, and the box a quarter turn away (back to the own angle
    // when the group turned it, else on to the turned one).
    let deg = if turned {
        -AUTO_TURN_DEG
    } else {
        AUTO_TURN_DEG
    };
    let (now, other) = if let [o] = shown.as_slice() {
        // One object: its centred boxes, which do not depend on where it
        // is, so a move of the frame cannot change a size in the last bit.
        (
            centred_arrange_bounds(o, knife)?.size(),
            centred_arrange_bounds_turned(o, knife, deg)?.size(),
        )
    } else {
        let boxes: Vec<(Rect, Rect)> = shown
            .iter()
            .map(|o| {
                let b = arrange_bounds(o, knife)?;
                let centred = centred_arrange_bounds_turned(o, knife, deg)?;
                let c = placement::auto_turn(b.center(), &[o.transform.center_mm], deg)[0];
                Some((b, centred + c.to_vec2()))
            })
            .collect::<Option<_>>()?;
        let now = boxes.iter().map(|(b, _)| *b).reduce(|a, b| a.union(b))?;
        // Each object's turned box, turned about the unit's box centre
        // instead of its own, as `placement::auto_units` does.
        let other = boxes
            .iter()
            .map(|(b, t)| placement::repivot(*t, b.center(), now.center(), deg))
            .reduce(|a, b| a.union(b))?;
        (now.size(), other.size())
    };
    let (size, turned_size): (Size, Size) = if turned { (other, now) } else { (now, other) };
    Some(Member {
        key: u.key,
        size,
        turned_size: may_turn.then_some(turned_size),
    })
}

/// The boxes `g` arranges around (empty when around_others is off): every
/// visible object outside `g` with a box, except overflow members of other
/// groups and outlines with a source inside `g`.
pub fn obstacles(doc: &Document, g: ObjectId, knife: Knife) -> Vec<Rect> {
    obstacles_in(doc, &doc.tree(), g, knife)
}

/// [`obstacles`] with the tree of `doc` already built.
fn obstacles_in(doc: &Document, tree: &Tree, g: ObjectId, knife: Knife) -> Vec<Rect> {
    if !settings_of(doc, g).is_some_and(|a| a.around_others) {
        return Vec::new();
    }
    let inside: BTreeSet<ObjectId> = tree.leaves_of(g).into_iter().collect();
    let overflow = doc.overflow_leaves();
    doc.objects
        .iter()
        .filter(|o| o.visible && !inside.contains(&o.id) && !overflow.contains_key(&o.id))
        .filter(|o| {
            !o.offset
                .as_ref()
                .is_some_and(|f| f.sources.iter().any(|s| inside.contains(&s.object)))
        })
        .filter_map(|o| arrange_bounds(o, knife))
        .collect()
}

/// No places and no overflow: what a group that is gone arranges.
fn nothing() -> GroupArranged {
    GroupArranged {
        places: Vec::new(),
        overflow: Vec::new(),
    }
}

/// The places of `g` with `frame` in place of its own: no change to `doc`.
/// `prepare`, then `layout::arrange` with the settings and `frame`.
/// `arrange_group` uses the same two steps, and so does the window's live preview.
pub fn plan_for(doc: &Document, g: ObjectId, frame: Rect, knife: Knife) -> GroupArranged {
    let Some(a) = settings_of(doc, g) else {
        return nothing();
    };
    let settings = AutoArrange { frame, ..a.clone() };
    let p = prepare(doc, g, knife);
    layout::arrange(&settings, &p.members, &p.obstacles)
}

/// Arranges `g` now: turns, moves, and stores `turned` and `overflow`.
pub fn arrange_group(doc: &mut Document, g: ObjectId, knife: Knife) -> GroupArranged {
    arrange_moving(doc, g, knife).0
}

/// Moves every object of the unit with `objects` by `d`: an outline
/// through its sources, carried along itself (the follow pass sets it
/// again).
fn shift(doc: &mut Document, objects: &[ObjectId], d: Vec2) {
    for id in moving(doc, objects) {
        if let Some(o) = doc.get_mut(id) {
            translate(o, d);
        }
    }
}

/// The ids of `set` among the children of `g`, in group order.
fn in_group_order(tree: &Tree, g: ObjectId, set: &BTreeSet<ObjectId>) -> Vec<ObjectId> {
    tree.children(Some(g))
        .into_iter()
        .filter(|c| set.contains(c))
        .collect()
}

/// [`arrange_group`], and the boxes before and after of every unit it
/// moved (only units that really moved).
fn arrange_moving(doc: &mut Document, g: ObjectId, knife: Knife) -> (GroupArranged, Vec<Rect>) {
    let tree = doc.tree();
    let Some(settings) = settings_of(doc, g).cloned() else {
        return (nothing(), Vec::new());
    };
    let units = units_in(doc, &tree, g);
    let was: BTreeSet<ObjectId> = settings.turned.iter().copied().collect();
    let prepared = prepare_units(doc, &tree, g, &units, knife);
    let arranged = layout::arrange(&settings, &prepared.members, &prepared.obstacles);
    // The group's own angle (and its parents') stays: the group turns a
    // unit, not itself, even when that unit is all it holds.
    let mut keep_angle = vec![g];
    keep_angle.extend(tree.ancestors(g));
    let unit_at: BTreeMap<ObjectId, usize> =
        units.iter().enumerate().map(|(i, u)| (u.key, i)).collect();
    let placed: BTreeSet<ObjectId> = arranged.places.iter().map(|p| p.key).collect();
    let mut turned: BTreeSet<ObjectId> = BTreeSet::new();
    // Units without a place (hidden, or without a box) keep their turn.
    for u in units.iter().filter(|u| !placed.contains(&u.key)) {
        if is_turned(u, &was) {
            turned.extend(&u.children);
        }
    }
    let mut moved = Vec::new();
    for place in &arranged.places {
        let Some(u) = unit_at.get(&place.key).map(|i| &units[*i]) else {
            continue;
        };
        if place.turned {
            turned.extend(&u.children);
        }
        let Some(old) = unit_box(doc, &u.objects, knife) else {
            continue;
        };
        if place.turned == is_turned(u, &was) {
            let d = place.at.origin() - old.origin();
            if d.hypot() >= PLACE_EPS_MM {
                shift(doc, &u.objects, d);
                moved.extend([old, old + d]);
            }
            continue;
        }
        // A turn (or a turn back) about the box centre, then the move
        // that puts the new box's top-left on the place.
        let deg = if place.turned {
            AUTO_TURN_DEG
        } else {
            -AUTO_TURN_DEG
        };
        // Every object of the unit exists: the units come from `doc`.
        let _ = turn_unit(doc, &u.objects, old.center(), deg, &keep_angle);
        let Some(new) = unit_box(doc, &u.objects, knife) else {
            continue;
        };
        let d = place.at.origin() - new.origin();
        shift(doc, &u.objects, d);
        moved.extend([old, new + d]);
    }
    let overflow: BTreeSet<ObjectId> = arranged
        .overflow
        .iter()
        .filter_map(|k| unit_at.get(k))
        .flat_map(|i| units[*i].children.iter().copied())
        .collect();
    let turned = in_group_order(&tree, g, &turned);
    let overflow = in_group_order(&tree, g, &overflow);
    if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
        a.turned = turned;
        a.overflow = overflow;
    }
    (arranged, moved)
}

/// True when `doc` has an Auto-arrange group.
fn has_auto(doc: &Document) -> bool {
    doc.groups.iter().any(|g| g.auto_arrange.is_some())
}

/// The ids of the Auto-arrange groups of `doc`, in `doc.groups` order.
fn auto_groups(doc: &Document) -> Vec<ObjectId> {
    doc.groups
        .iter()
        .filter(|g| g.auto_arrange.is_some())
        .map(|g| g.id)
        .collect()
}

/// True when `a` and `b` agree in everything a layout reads of an object
/// but its transform: the cheap checks, no cut geometry built.
fn same_shape(a: &Object, b: &Object) -> bool {
    Arc::ptr_eq(&a.geometry, &b.geometry)
        && a.local_bounds == b.local_bounds
        && a.frame == b.frame
        && a.shapes == b.shapes
}

/// [`same_shape`], and the same transform, visible flag and cut options.
fn same_object(a: &Object, b: &Object) -> bool {
    same_shape(a, b) && a.transform == b.transform && a.visible == b.visible && a.cut == b.cut
}

/// True when the settings of `a` and `b` agree, apart from `turned` and
/// `overflow` (which the pass writes itself).
fn same_settings(a: &AutoArrange, b: &AutoArrange) -> bool {
    let AutoArrange {
        frame,
        layout,
        across,
        down,
        spacing_mm,
        allow_turning,
        around_others,
        turned: _,
        overflow: _,
    } = a;
    *frame == b.frame
        && *layout == b.layout
        && *across == b.across
        && *down == b.down
        && *spacing_mm == b.spacing_mm
        && *allow_turning == b.allow_turning
        && *around_others == b.around_others
}

/// True when closed rectangles `a` and `b` meet (touching counts).
fn touches(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// The frame of `a` grown by its spacing: the zone in which an outside
/// box can change its layout.
fn zone(a: &AutoArrange) -> Rect {
    a.frame.inflate(a.spacing_mm, a.spacing_mm)
}

/// Rule 1: the frame of every Auto-arrange group whose objects (the linked
/// outlines aside, they follow their sources) all moved by the same
/// non-zero vector, and changed in nothing else, moves by that vector.
fn follow_frames(doc: &mut Document, before: &Document) {
    let (tree, btree) = (doc.tree(), before.tree());
    let now: BTreeMap<ObjectId, &Object> = doc.objects.iter().map(|o| (o.id, o)).collect();
    let was: BTreeMap<ObjectId, &Object> = before.objects.iter().map(|o| (o.id, o)).collect();
    let mut moves: Vec<(ObjectId, Vec2)> = Vec::new();
    for g in auto_groups(doc) {
        if settings_of(doc, g) != settings_of(before, g) {
            continue;
        }
        let leaves = tree.leaves_of(g);
        let set: BTreeSet<ObjectId> = leaves.iter().copied().collect();
        if set != btree.leaves_of(g).into_iter().collect() {
            continue;
        }
        let mut d: Option<Vec2> = None;
        let mut alike = true;
        for id in &leaves {
            let (Some(o), Some(b)) = (now.get(id), was.get(id)) else {
                alike = false;
                break;
            };
            if o.offset.is_some() {
                continue;
            }
            let (t, bt) = (o.transform, b.transform);
            if !same_shape(o, b)
                || t.scale_x != bt.scale_x
                || t.scale_y != bt.scale_y
                || t.rotation_deg != bt.rotation_deg
                || t.mirror != bt.mirror
            {
                alike = false;
                break;
            }
            let dl = t.center_mm - bt.center_mm;
            match d {
                None => d = Some(dl),
                Some(d0)
                    if (dl.x - d0.x).abs() <= FOLLOW_EPS_MM
                        && (dl.y - d0.y).abs() <= FOLLOW_EPS_MM => {}
                Some(_) => {
                    alike = false;
                    break;
                }
            }
        }
        if let (true, Some(d)) = (alike, d)
            && d != Vec2::ZERO
        {
            moves.push((g, d));
        }
    }
    for (g, d) in moves {
        if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
            a.frame = a.frame + d;
        }
    }
}

/// Rule 2: every unit a group turned in `before` turns back by a quarter
/// turn about its box centre when it left the group, the group is gone or
/// no Auto-arrange group any more, or it is Grid now, or turning is off.
/// It also leaves the group's `turned` list, so it never turns back twice.
fn turn_back(doc: &mut Document, before: &Document, knife: Knife) {
    let btree = before.tree();
    let tree = doc.tree();
    for bg in before.groups.iter() {
        let Some(b) = bg.auto_arrange.as_ref().filter(|b| !b.turned.is_empty()) else {
            continue;
        };
        let g = bg.id;
        let all_back = match settings_of(doc, g) {
            None => true,
            Some(a) => a.layout == Layout::Grid || !a.allow_turning,
        };
        let keep_angle: Vec<ObjectId> = if tree.is_group(g) {
            std::iter::once(g).chain(tree.ancestors(g)).collect()
        } else {
            Vec::new()
        };
        let turned: BTreeSet<ObjectId> = b.turned.iter().copied().collect();
        for u in units_in(before, &btree, g) {
            if !is_turned(&u, &turned) {
                continue;
            }
            let left = u
                .children
                .iter()
                .any(|c| doc.has_node(*c) && tree.parent(*c) != Some(g));
            if !(all_back || left) {
                continue;
            }
            let objects: Vec<ObjectId> = u
                .objects
                .iter()
                .copied()
                .filter(|id| doc.get(*id).is_some())
                .collect();
            if let Some(centre) = turn_centre(doc, &objects, knife) {
                // Every object exists: filtered just above.
                let _ = turn_unit(doc, &objects, centre, -AUTO_TURN_DEG, &keep_angle);
            }
            if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
                a.turned.retain(|c| !u.children.contains(c));
            }
        }
    }
}

/// The point a unit with `objects` turns about: its box centre, or for a
/// unit without a box the centre of its objects' centres. `None` without
/// objects.
fn turn_centre(doc: &Document, objects: &[ObjectId], knife: Knife) -> Option<kurbo::Point> {
    if let Some(b) = unit_box(doc, objects, knife) {
        return Some(b.center());
    }
    objects
        .iter()
        .filter_map(|id| doc.get(*id))
        .map(|o| Rect::from_points(o.transform.center_mm, o.transform.center_mm))
        .reduce(|a, b| a.union(b))
        .map(|r| r.center())
}

/// The Auto-arrange groups to arrange after a change from `before` to
/// `doc`, the directly changed ones first (in `doc.groups` order), then
/// those changed only through an outside object.
pub fn affected(
    before: &Document,
    doc: &Document,
    knife: Knife,
    knife_changed: bool,
) -> Vec<ObjectId> {
    let autos = auto_groups(doc);
    if autos.is_empty() {
        return Vec::new();
    }
    let (tree, btree) = (doc.tree(), before.tree());
    let was: BTreeMap<ObjectId, &Object> = before.objects.iter().map(|o| (o.id, o)).collect();
    let now: BTreeMap<ObjectId, &Object> = doc.objects.iter().map(|o| (o.id, o)).collect();
    // Objects added or changed in a cheap field, and objects removed.
    let changed: BTreeSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| was.get(&o.id).is_none_or(|b| !same_object(b, o)))
        .map(|o| o.id)
        .chain(
            before
                .objects
                .iter()
                .filter(|o| !now.contains_key(&o.id))
                .map(|o| o.id),
        )
        .collect();
    let mut direct = Vec::new();
    let mut through = Vec::new();
    // The old and new box of each changed object that really changed for
    // an outside group (added, removed, shown or hidden, or a new box),
    // worked out only when a group asks.
    let mut outside: BTreeMap<ObjectId, Vec<Rect>> = BTreeMap::new();
    for g in autos {
        let Some(a) = settings_of(doc, g) else {
            continue;
        };
        let hit = knife_changed
            || match settings_of(before, g) {
                None => true,
                Some(b) => {
                    !same_settings(a, b)
                        || tree.leaves_of(g).iter().any(|l| changed.contains(l))
                        || units_in(before, &btree, g) != units_in(doc, &tree, g)
                }
            };
        if hit {
            direct.push(g);
            continue;
        }
        if !a.around_others {
            continue;
        }
        let zone = zone(a);
        let touched = changed.iter().filter(|id| !tree.within(**id, g)).any(|id| {
            outside
                .entry(*id)
                .or_insert_with(|| changed_boxes(was.get(id), now.get(id), knife))
                .iter()
                .any(|b| touches(*b, zone))
        });
        if touched {
            through.push(g);
        }
    }
    direct.extend(through);
    direct
}

/// The old and new box of an object that changed: both when it was added,
/// removed, shown, hidden or got a new box; none when its box and visible
/// flag stayed the same.
fn changed_boxes(was: Option<&&Object>, now: Option<&&Object>, knife: Knife) -> Vec<Rect> {
    let old = was.and_then(|o| arrange_bounds(o, knife));
    let new = now.and_then(|o| arrange_bounds(o, knife));
    let same = match (was, now) {
        (Some(b), Some(o)) => b.visible == o.visible && old == new,
        _ => false,
    };
    if same {
        return Vec::new();
    }
    old.into_iter().chain(new).collect()
}

/// The whole pass. Returns the groups it arranged, in order.
pub fn run(
    doc: &mut Document,
    before: &Document,
    knife: Knife,
    knife_changed: bool,
) -> Vec<ObjectId> {
    if !has_auto(doc) && !has_auto(before) {
        return Vec::new();
    }
    follow_frames(doc, before);
    turn_back(doc, before, knife);
    let mut queue = affected(before, doc, knife, knife_changed);
    let mut at = 0;
    while at < queue.len() {
        let g = queue[at];
        at += 1;
        let (_, moved) = arrange_moving(doc, g, knife);
        if moved.is_empty() {
            continue;
        }
        // A group next to a unit that moved arranges too, once, last.
        for h in auto_groups(doc) {
            if queue.contains(&h) {
                continue;
            }
            let Some(a) = settings_of(doc, h).filter(|a| a.around_others) else {
                continue;
            };
            let zone = zone(a);
            if moved.iter().any(|b| touches(*b, zone)) {
                queue.push(h);
            }
        }
    }
    queue
}
