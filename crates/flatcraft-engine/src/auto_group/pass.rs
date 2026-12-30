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

use flatcraft_core::auto_arrange::{AutoArrange, Fit, Layout, WhyBoxes};
use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::nodes::Tree;
use kurbo::{Rect, Size, Vec2};

use super::layout::{self, Member};
use super::shapes::{self, Fitted, Shaping};
use crate::commands::arrange::{moving, tidy_angles, turn_unit};
use crate::commands::{
    arrange_bounds, centred_arrange_bounds, centred_arrange_bounds_turned, translate,
};
use crate::cutgeom::Knife;
use crate::earlier::around::Around;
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
/// with a source outside `g`, or around every child of `g`, is no unit
/// (it follows).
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
    let all = outline_sources(doc);
    let outlines: BTreeSet<ObjectId> = all.iter().map(|(o, _)| *o).collect();
    // The children that are no outline: the members an outline can surround.
    let members: BTreeSet<ObjectId> = children
        .iter()
        .copied()
        .filter(|c| !outlines.contains(c))
        .collect();
    let (joining, following): (Vec<_>, Vec<_>) = all
        .into_iter()
        .filter(|(outline, _)| child_of.contains_key(outline))
        .partition(|(_, sources)| {
            let held: BTreeSet<ObjectId> = sources
                .iter()
                .filter_map(|s| child_of.get(s))
                .copied()
                .collect();
            // All sources inside, and not every member: an outline around
            // the whole group follows it and joins no unit.
            sources.iter().all(|s| child_of.contains_key(s)) && held != members
        });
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
/// units and units without a box left out) and its obstacles, `earlier` cuts
/// with them.
pub fn prepare(doc: &Document, g: ObjectId, knife: Knife, earlier: &Around) -> Prepared {
    let tree = doc.tree();
    let units = units_in(doc, &tree, g);
    prepare_units(doc, &tree, g, &units, knife, None, earlier)
}

/// [`prepare`] for the units of `g`, already worked out. With `near`, only
/// the obstacles whose box touches it (see [`obstacles_in`]).
fn prepare_units(
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
    units: &[Unit],
    knife: Knife,
    near: Option<Rect>,
    earlier: &Around,
) -> Prepared {
    let mut obstacles = obstacles_in(doc, tree, g, knife, near);
    obstacles.extend(earlier.of_group(doc, tree, g));
    prepare_with(doc, g, units, knife, obstacles)
}

/// [`prepare_units`] with the obstacles already found.
fn prepare_with(
    doc: &Document,
    g: ObjectId,
    units: &[Unit],
    knife: Knife,
    obstacles: Vec<Rect>,
) -> Prepared {
    let a = settings_of(doc, g);
    let turned: BTreeSet<ObjectId> = a
        .map(|a| a.turned.iter().copied().collect())
        .unwrap_or_default();
    // A half turn and more are only of a group by shape: turned back first.
    let more = |u: &Unit| match a.map_or(0.0, |a| turn_of(u, a)) {
        AUTO_TURN_DEG => 0.0,
        deg => deg,
    };
    let doc = &*shapes::at_own_angle(doc, units, more, knife);
    // An Auto-copy group's units are alike: the source's member, worked
    // out once, stands for every shown unit.
    let members = match source_member(doc, g, units, knife) {
        Some(m) => units
            .iter()
            .filter(|u| counted(doc, &u.objects).is_some())
            .map(|u| Member { key: u.key, ..m })
            .collect(),
        None => units
            .iter()
            .filter_map(|u| member(doc, u, is_turned(u, &turned), knife))
            .collect(),
    };
    Prepared { members, obstacles }
}

/// The layout member of the source unit of Auto-copy group `g` (whose
/// `units` these are): what every unit of the group takes. `None` for any
/// other group, and when the source is hidden or has no box.
pub(crate) fn source_member(
    doc: &Document,
    g: ObjectId,
    units: &[Unit],
    knife: Knife,
) -> Option<Member<ObjectId>> {
    let a = settings_of(doc, g)?;
    let source = a.copies.as_ref()?.source;
    let u = units.iter().find(|u| u.children.contains(&source))?;
    let turned = u.children.iter().any(|c| a.turned.contains(c));
    member(doc, u, turned, knife)
}

/// True when the group turned unit `u` (one of its children is listed).
fn is_turned(u: &Unit, turned: &BTreeSet<ObjectId>) -> bool {
    u.children.iter().any(|c| turned.contains(c))
}

/// By how many degrees the group with the settings `a` turned unit `u`.
pub(super) fn turn_of(u: &Unit, a: &AutoArrange) -> f64 {
    let turns = u.children.iter().map(|c| a.turn_of(*c));
    turns.fold(0.0, f64::max)
}

/// The objects of a unit that count for its box: the visible ones but
/// bridges (a bridge drawn a little long never widens its unit). `None`
/// when none is visible (a hidden unit takes no place).
pub(super) fn counted<'a>(doc: &'a Document, objects: &[ObjectId]) -> Option<Vec<&'a Object>> {
    let shown: Vec<&Object> = objects
        .iter()
        .filter_map(|id| doc.get(*id))
        .filter(|o| o.visible && o.bridge.is_none())
        .collect();
    (!shown.is_empty()).then_some(shown)
}

/// The box of the unit with `objects` now: the union of its visible
/// objects' boxes. `None` when it is hidden, or one of them has no box.
pub(crate) fn unit_box(doc: &Document, objects: &[ObjectId], knife: Knife) -> Option<Rect> {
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
pub(crate) fn member(
    doc: &Document,
    u: &Unit,
    turned: bool,
    knife: Knife,
) -> Option<Member<ObjectId>> {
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
    obstacles_in(doc, &doc.tree(), g, knife, None)
}

/// [`obstacles`] with the tree of `doc` already built. With `near` (a
/// frame grown by the spacing), only the obstacles whose box touches it:
/// only those can change a place, because the members sit inside the
/// frame and the overflow row ignores obstacles. A cheap box finds them,
/// so the cut box is built only for objects near the frame.
pub(super) fn obstacles_in(
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
    knife: Knife,
    near: Option<Rect>,
) -> Vec<Rect> {
    if !settings_of(doc, g).is_some_and(|a| a.around_others) {
        return Vec::new();
    }
    let inside: BTreeSet<ObjectId> = tree.leaves_of(g).into_iter().collect();
    obstacles_except(doc, &inside, knife, near)
}

/// The boxes of every visible object with a box, except bridges, the
/// objects `inside`, outlines with a source among them, and overflow
/// members of Auto-arrange and Auto-copy groups. With `near`, only those
/// whose box touches it (see [`obstacles_in`]).
pub(crate) fn obstacles_except(
    doc: &Document,
    inside: &BTreeSet<ObjectId>,
    knife: Knife,
    near: Option<Rect>,
) -> Vec<Rect> {
    others(doc, inside, near)
        .filter_map(|o| arrange_bounds(o, knife))
        .collect()
}

/// The objects of [`obstacles_except`].
pub(super) fn others<'a>(
    doc: &'a Document,
    inside: &'a BTreeSet<ObjectId>,
    near: Option<Rect>,
) -> impl Iterator<Item = &'a Object> {
    let overflow = doc.overflow_leaves();
    doc.objects
        .iter()
        .filter(move |o| o.visible && !inside.contains(&o.id) && !overflow.contains_key(&o.id))
        // A bridge holds what is under it; it takes no room of its own.
        .filter(|o| o.bridge.is_none())
        .filter(move |o| {
            !o.offset
                .as_ref()
                .is_some_and(|f| f.sources.iter().any(|s| inside.contains(&s.object)))
        })
        .filter(move |o| near.is_none_or(|z| cheap_box(o).is_some_and(|b| touches(b, z))))
}

/// A box never smaller than [`arrange_bounds`], without building the cut
/// geometry: the drawn paths grown by the furthest stroke reach, or the
/// placed frame of an object without geometry.
fn cheap_box(o: &Object) -> Option<Rect> {
    crate::cutgeom::loose_object_bounds(o).or_else(|| crate::commands::placed_frame(o))
}

/// No places and no overflow: what a group that is gone arranges.
pub(super) fn nothing() -> GroupArranged {
    GroupArranged {
        places: Vec::new(),
        overflow: Vec::new(),
    }
}

/// The places of `g` with `frame` in place of its own: no change to `doc`.
/// `prepare` (its obstacles only those near `frame`, the rest cannot
/// change a place), then `layout::arrange` with the settings and `frame`.
/// `arrange_group` uses the same two steps, and so does the window's live preview.
/// A group by shape is packed `with` the outlines; the live preview shows it by
/// boxes.
pub fn plan_for(
    doc: &Document,
    g: ObjectId,
    frame: Rect,
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> GroupArranged {
    let Some(a) = settings_of(doc, g) else {
        return nothing();
    };
    let settings = AutoArrange { frame, ..a.clone() };
    let tree = doc.tree();
    let units = units_in(doc, &tree, g);
    if settings.by_shape() {
        return shapes::plan(doc, &tree, g, &units, &settings, knife, earlier, with).arranged;
    }
    let near = Some(zone(&settings));
    let p = prepare_units(doc, &tree, g, &units, knife, near, earlier);
    layout::arrange(&settings, &p.members, &p.obstacles)
}

/// Finds the frame of `g`, a new group by shape that nobody gave one: nothing
/// may fall out of it. Its units are packed once with all the room they may need,
/// and the frame ends where they do, or stays when they fit into it or lie well
/// in it already. Gives where it has to end when the group goes by boxes after
/// all ([`end_frame`]), `None` when no frame is long enough.
pub fn find_frame(
    doc: &mut Document,
    g: ObjectId,
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> Option<f64> {
    let a = settings_of(doc, g).filter(|a| a.by_shape()).cloned()?;
    let frame = a.frame;
    let far = far_down(doc, g, knife, earlier);
    // By boxes first: that takes no work, and by shape it is never longer.
    let tree = doc.tree();
    let units = units_in(doc, &tree, g);
    let members: Vec<Member<ObjectId>> = {
        let (_, shown) = shapes::members(doc, &units, &a, knife);
        shown.iter().map(|(_, m)| *m).collect()
    };
    let until = |y1: f64| AutoArrange {
        frame: Rect { y1, ..frame },
        ..a.clone()
    };
    let by_boxes = |y1: f64| {
        let a = until(y1);
        let boxes = shapes::in_the_way(doc, &tree, g, &a, knife, earlier);
        layout::arrange(&a, &members, &boxes)
    };
    let for_boxes = shortest(frame, far, by_boxes).unwrap_or(far);
    let tall = until(for_boxes);
    let plan = shapes::plan(doc, &tree, g, &units, &tall, knife, earlier, with);
    if !plan.arranged.overflow.is_empty() {
        with.start_over(g);
        return None;
    }
    let y1 = plan.needs.min(for_boxes);
    let longer =
        y1 > frame.y1 && !shapes::lie_well(doc, &tree, g, &units, &a, knife, earlier, with);
    if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
        // Not tried a second time when all the work was not enough.
        a.too_much = plan.too_much;
        if longer {
            a.frame.y1 = y1;
        }
    }
    with.start_over(g);
    Some(for_boxes)
}

/// How far down the units of `g` reach at most, one under the other and under
/// all that is in the way.
fn far_down(doc: &Document, g: ObjectId, knife: Knife, earlier: &Around) -> f64 {
    let Some(a) = settings_of(doc, g) else {
        return 0.0;
    };
    let (frame, spacing) = (a.frame, a.spacing_mm);
    let all = prepare(doc, g, knife, earlier);
    let sides = |m: &Member<ObjectId>| m.size.width.max(m.size.height) + spacing;
    let beside = |b: &&Rect| b.x0 <= frame.x1 + spacing && b.x1 >= frame.x0 - spacing;
    let below = all.obstacles.iter().filter(beside).map(|b| b.y1);
    let far = below.fold(frame.y1, f64::max) + spacing;
    far + all.members.iter().map(sides).sum::<f64>()
}

/// Where a frame that is at least as long as `frame` can end so that all units
/// fit as `plan` packs them; `None` when they do not even fit down to `far`.
fn shortest(frame: Rect, far: f64, plan: impl Fn(f64) -> GroupArranged) -> Option<f64> {
    let tall = plan(far);
    if !tall.overflow.is_empty() {
        return None;
    }
    let ends = tall.places.iter().map(|p| p.at.y1).fold(frame.y1, f64::max);
    // The same places fit a frame that ends right under them.
    let tries = [ends, ends + 1.0, ends + 10.0].into_iter();
    let mut tries = tries.filter(|y1| *y1 < far);
    Some((tries.find(|y1| plan(*y1).overflow.is_empty())).unwrap_or(far))
}

/// Sets where the frame of `g` ends.
pub fn end_frame(doc: &mut Document, g: ObjectId, y1: f64) {
    if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
        a.frame.y1 = y1;
    }
}

/// Arranges `g` now: turns, moves, and stores `turned` and `overflow`. It
/// keeps clear of `earlier` cuts, also with Arrange around others off: that
/// is about the objects of the design. For a group that asks for shapes it also
/// says how that went.
pub fn arrange_group(
    doc: &mut Document,
    g: ObjectId,
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> (GroupArranged, Option<Fitted>) {
    let (arranged, fitted, _) = arrange_moving(doc, g, knife, earlier, with);
    (arranged, fitted)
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
fn arrange_moving(
    doc: &mut Document,
    g: ObjectId,
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> (GroupArranged, Option<Fitted>, Vec<Rect>) {
    let mut tree = doc.tree();
    let mut units = units_in(doc, &tree, g);
    // An Auto-copy group first gets the units it should hold; the boxes of
    // the copies it lost count as moved.
    let synced = super::copies::sync_count(doc, g, &tree, &units, knife, earlier);
    if synced.changed {
        tree = doc.tree();
        units = units_in(doc, &tree, g);
    }
    let Some(settings) = settings_of(doc, g).cloned() else {
        return (nothing(), None, synced.removed);
    };
    let mut moved = synced.removed;
    if settings.by_shape() {
        let plan = shapes::plan(doc, &tree, g, &units, &settings, knife, earlier, with);
        let (mut arranged, mut fitted) = (plan.arranged, plan.fitted);
        // As in Arrange once: what By shape alone brings too near to an earlier
        // cut is not taken.
        let ask = fitted.used == Fit::Shapes && !fitted.kept && !earlier.is_idle();
        let as_it_was = ask.then(|| doc.clone());
        let mut own = settle(doc, &tree, g, &units, &settings, &arranged, knife);
        if let Some(mut other) = as_it_was {
            let near = with.near(doc, knife, earlier);
            if near > 0 {
                let by_boxes = settle(
                    &mut other,
                    &tree,
                    g,
                    &units,
                    &settings,
                    &plan.by_boxes,
                    knife,
                );
                if near > with.near(&other, knife, earlier) {
                    *doc = other;
                    (arranged, own) = (plan.by_boxes, by_boxes);
                    fitted = Fitted::boxes(WhyBoxes::NearEarlierCuts);
                }
            }
        }
        if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
            a.why_boxes = fitted.why_boxes;
            a.too_much = plan.too_much;
        }
        moved.extend(own);
        return (arranged, Some(fitted), moved);
    }
    // The obstacles near the frame, unless the count search found them:
    // the change of the units does not change them.
    let prepared = match synced.obstacles {
        Some(obstacles) => prepare_with(doc, g, &units, knife, obstacles),
        None => {
            let near = Some(zone(&settings));
            prepare_units(doc, &tree, g, &units, knife, near, earlier)
        }
    };
    let arranged = layout::arrange(&settings, &prepared.members, &prepared.obstacles);
    moved.extend(settle(doc, &tree, g, &units, &settings, &arranged, knife));
    if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
        a.why_boxes = None;
        a.too_much = None;
    }
    (arranged, None, moved)
}

/// Turns and moves the `units` of `g` to the places of `arranged`, and stores
/// `turned` and `overflow`. `settings` are those of `g` before. Gives the boxes
/// before and after of every unit that moved.
fn settle(
    doc: &mut Document,
    tree: &Tree,
    g: ObjectId,
    units: &[Unit],
    settings: &AutoArrange,
    arranged: &GroupArranged,
    knife: Knife,
) -> Vec<Rect> {
    // The group's own angle (and its parents') stays: the group turns a
    // unit, not itself, even when that unit is all it holds.
    let mut keep_angle = vec![g];
    keep_angle.extend(tree.ancestors(g));
    let unit_at: BTreeMap<ObjectId, usize> =
        units.iter().enumerate().map(|(i, u)| (u.key, i)).collect();
    let placed: BTreeSet<ObjectId> = arranged.places.iter().map(|p| p.key).collect();
    let mut turned: BTreeMap<ObjectId, f64> = BTreeMap::new();
    // Units without a place (hidden, or without a box) keep their turn.
    for u in units.iter().filter(|u| !placed.contains(&u.key)) {
        let deg = turn_of(u, settings);
        turned.extend(u.children.iter().map(|c| (*c, deg)));
    }
    let mut moved = Vec::new();
    for place in &arranged.places {
        let Some(u) = unit_at.get(&place.key).map(|i| &units[*i]) else {
            continue;
        };
        turned.extend(u.children.iter().map(|c| (*c, place.turn_deg)));
        let Some(old) = unit_box(doc, &u.objects, knife) else {
            continue;
        };
        let was = turn_of(u, settings);
        if place.turn_deg == was {
            let d = place.at.origin() - old.origin();
            if d.hypot() >= PLACE_EPS_MM {
                shift(doc, &u.objects, d);
                moved.extend([old, old + d]);
            }
            continue;
        }
        // A turn (or a turn back) about the box centre, then the move
        // that puts the new box's top-left on the place.
        let done = turn_unit(
            doc,
            &u.objects,
            old.center(),
            place.turn_deg - was,
            &keep_angle,
        );
        debug_assert!(done.is_ok(), "the units come from the document");
        if settings.by_shape() || was > AUTO_TURN_DEG {
            tidy_angles(doc, &u.objects, &keep_angle);
        }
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
    let overflow = in_group_order(tree, g, &overflow);
    let children = tree.children(Some(g));
    if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
        a.keep_turned(|_| false);
        for c in children {
            a.set_turn(c, turned.get(&c).copied().unwrap_or(0.0));
        }
        a.overflow = overflow;
    }
    moved
}

/// True when `doc` has an Auto-arrange group.
pub(crate) fn has_auto(doc: &Document) -> bool {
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

/// True when the settings of `a` and `b` agree, copies included, apart
/// from what the pass writes itself: `turned`, `overflow`, `why_boxes` and
/// `too_much`.
pub(crate) fn same_settings(a: &AutoArrange, b: &AutoArrange) -> bool {
    let AutoArrange {
        frame,
        layout,
        across,
        down,
        spacing_mm,
        allow_turning,
        around_others,
        turned: _,
        turned_180: _,
        turned_270: _,
        overflow: _,
        copies,
        fit,
        why_boxes: _,
        too_much: _,
    } = a;
    *frame == b.frame
        && *layout == b.layout
        && *across == b.across
        && *down == b.down
        && *spacing_mm == b.spacing_mm
        && *allow_turning == b.allow_turning
        && *around_others == b.around_others
        && *copies == b.copies
        && *fit == b.fit
}

/// True when closed rectangles `a` and `b` meet (touching counts).
pub(crate) fn touches(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

/// The frame of `a` grown by its spacing: the zone in which an outside
/// box can change its layout.
pub(crate) fn zone(a: &AutoArrange) -> Rect {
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

/// Rule 2: every unit a group turned in `before` turns back by that turn
/// about its box centre when it left the group, the group is gone,
/// or it is Grid now, or turning is off. A group that is still there as a
/// normal group (turned into one) leaves the units still in it alone:
/// their angle becomes their own. A turned unit also leaves the group's
/// `turned` list, so it never turns back twice.
fn turn_back(doc: &mut Document, before: &Document, knife: Knife) {
    let btree = before.tree();
    let tree = doc.tree();
    for bg in before.groups.iter() {
        let Some(b) = bg.auto_arrange.as_ref().filter(|b| b.has_turned()) else {
            continue;
        };
        let g = bg.id;
        let all_back = match settings_of(doc, g) {
            None => !tree.is_group(g),
            Some(a) => a.layout == Layout::Grid || !a.allow_turning,
        };
        let keep_angle: Vec<ObjectId> = if tree.is_group(g) {
            std::iter::once(g).chain(tree.ancestors(g)).collect()
        } else {
            Vec::new()
        };
        for u in units_in(before, &btree, g) {
            let deg = turn_of(&u, b);
            if deg == 0.0 {
                continue;
            }
            // A child wrapped with its bridges in a group the group still
            // turns has not left.
            let still_turned = |p: ObjectId| {
                tree.parent(p) == Some(g)
                    && settings_of(doc, g).is_some_and(|a| a.turn_of(p) != 0.0)
            };
            let left = u.children.iter().any(|c| {
                doc.has_node(*c)
                    && tree.parent(*c) != Some(g)
                    && !tree.parent(*c).is_some_and(still_turned)
            });
            // The command that changed the settings may have turned it back.
            let is_back = settings_of(doc, g).is_some_and(|a| turn_of(&u, a) == 0.0);
            if !(left || all_back && !is_back) {
                continue;
            }
            let objects: Vec<ObjectId> = u
                .objects
                .iter()
                .copied()
                .filter(|id| doc.get(*id).is_some())
                .collect();
            if let Some(centre) = turn_centre(doc, &objects, knife) {
                let turned = turn_unit(doc, &objects, centre, -deg, &keep_angle);
                debug_assert!(turned.is_ok(), "the objects were filtered just above");
                if b.by_shape() || deg > AUTO_TURN_DEG {
                    tidy_angles(doc, &objects, &keep_angle);
                }
            }
            if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
                a.keep_turned(|c| !u.children.contains(c));
            }
        }
    }
}

/// The point a unit with `objects` turns about: its box centre, or for a
/// unit without a box the centre of its objects' centres. `None` without
/// objects.
pub(super) fn turn_centre(
    doc: &Document,
    objects: &[ObjectId],
    knife: Knife,
) -> Option<kurbo::Point> {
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
/// those changed only through an outside object. `job_changed` says that what
/// the places by shape depend on in the job did ([`Shaping`]).
pub fn affected(
    before: &Document,
    doc: &Document,
    knife: Knife,
    knife_changed: bool,
    job_changed: bool,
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
    // Their cheap boxes, old and new (see [`cheap_box`]).
    let mut cheap: BTreeMap<ObjectId, Vec<Rect>> = BTreeMap::new();
    for g in autos {
        let Some(a) = settings_of(doc, g) else {
            continue;
        };
        let hit = knife_changed
            || (job_changed && a.by_shape())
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
            // The cheap boxes first: an object far from the frame needs no
            // cut box at all.
            let near = cheap
                .entry(*id)
                .or_insert_with(|| {
                    [was.get(id), now.get(id)]
                        .into_iter()
                        .flatten()
                        .filter_map(|o| cheap_box(o))
                        .collect()
                })
                .iter()
                .any(|b| touches(*b, zone));
            // The box of an object says nothing of its bays.
            near && (a.by_shape()
                || outside
                    .entry(*id)
                    .or_insert_with(|| changed_boxes(was.get(id), now.get(id), knife))
                    .iter()
                    .any(|b| touches(*b, zone)))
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

/// The whole pass, around `earlier` cuts, by shape `with` the outlines. Returns
/// the groups it arranged, in order. While `with` says to wait, those by shape
/// among them did not arrange and are for [`arrange_these`] later.
pub fn run(
    doc: &mut Document,
    before: &Document,
    knife: Knife,
    knife_changed: bool,
    earlier: &Around,
    with: &Shaping,
) -> Vec<ObjectId> {
    if !has_auto(doc) && !has_auto(before) {
        return Vec::new();
    }
    // A bridge added, changed or removed in an Auto-copy source: the
    // copies go, and the count below makes them again from the source.
    super::copies::rebridge(doc, before);
    follow_frames(doc, before);
    turn_back(doc, before, knife);
    // The units of an Auto-copy group stay alike: a turn, mirror or hide
    // of one object applies to its linked copies in the group.
    super::copies::sync_units(doc, before, knife);
    let queue = affected(before, doc, knife, knife_changed, with.job_changed);
    arrange_these(doc, queue, knife, earlier, with)
}

/// Arranges the groups of `queue`, and those next to a unit that moved. Returns
/// all of them, in order.
pub(crate) fn arrange_these(
    doc: &mut Document,
    mut queue: Vec<ObjectId>,
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> Vec<ObjectId> {
    let mut at = 0;
    while at < queue.len() {
        let g = queue[at];
        at += 1;
        if with.wait && settings_of(doc, g).is_some_and(AutoArrange::by_shape) {
            continue;
        }
        let (_, _, moved) = arrange_moving(doc, g, knife, earlier, with);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cutgeom::tests::CUT_BOUNDS_CALLS;
    use flatcraft_core::document::{JobSettings, Source};
    use flatcraft_core::geometry::CutPath;
    use kurbo::{BezPath, Point};

    /// Adds a filled `w` x `h` rectangle (its own geometry) centred at `c`.
    fn add(doc: &mut Document, w: f64, h: f64, c: Point) -> ObjectId {
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((w, 0.0));
        path.line_to((w, h));
        path.line_to((0.0, h));
        path.close_path();
        let id = doc.add(
            "r".into(),
            Source::Svg {
                name: "r".into(),
                bytes: Vec::new().into(),
            },
            vec![CutPath {
                path,
                color: None,
                label: None,
                paint: Default::default(),
            }],
        );
        doc.get_mut(id).unwrap().transform.center_mm = c;
        id
    }

    fn calls() -> usize {
        CUT_BOUNDS_CALLS.with(std::cell::Cell::get)
    }

    #[test]
    fn far_objects_never_get_a_cut_box() {
        let mut doc = Document::new(JobSettings::single(
            String::new(),
            String::new(),
            String::new(),
        ));
        let members: Vec<ObjectId> = (0..3)
            .map(|k| {
                add(
                    &mut doc,
                    20.0,
                    10.0,
                    Point::new(200.0 + 30.0 * f64::from(k), 200.0),
                )
            })
            .collect();
        // 500 objects (more than the box memo holds), far from the frame.
        let far: Vec<ObjectId> = (0..500)
            .map(|k| {
                let c = Point::new(
                    400.0 + f64::from(k % 25) * 12.0,
                    400.0 + f64::from(k / 25) * 12.0,
                );
                add(&mut doc, 5.0 + f64::from(k % 7) * 0.1, 5.0, c)
            })
            .collect();
        let knife = Knife::default();
        let before = doc.clone();
        let g = doc.group_auto(
            &members,
            "Group 1".into(),
            AutoArrange::new(Rect::new(20.0, 20.0, 120.0, 120.0)),
        );
        let start = calls();
        assert_eq!(
            run(
                &mut doc,
                &before,
                knife,
                false,
                &Around::default(),
                &Shaping::default()
            ),
            vec![g]
        );
        // The members' boxes (each a few times), never the far objects'.
        assert!(calls() - start < 50, "{} cut boxes", calls() - start);
        // A far object nudged: no group is affected, two cut boxes at most.
        let before = doc.clone();
        doc.get_mut(far[0]).unwrap().transform.center_mm.x += 0.1;
        let start = calls();
        assert!(
            run(
                &mut doc,
                &before,
                knife,
                false,
                &Around::default(),
                &Shaping::default()
            )
            .is_empty()
        );
        assert!(calls() - start <= 2, "{} cut boxes", calls() - start);
        // A member resized: the group arranges, again without the far boxes.
        let before = doc.clone();
        doc.get_mut(members[0]).unwrap().transform.scale_x = 1.5;
        let start = calls();
        assert_eq!(
            run(
                &mut doc,
                &before,
                knife,
                false,
                &Around::default(),
                &Shaping::default()
            ),
            vec![g]
        );
        assert!(calls() - start < 50, "{} cut boxes", calls() - start);
    }
}
