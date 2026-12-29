//! Auto-copy groups: a group that fills its frame with linked copies of
//! one unit (an object or a plain group). This module holds the count
//! search, the plan of a group's units and the texts the commands and the
//! window share.
//!
//! The count is a pure function of the settings, the source's layout
//! member and the obstacles near the frame. It never depends on the count
//! the group had before.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use flatcraft_core::auto_arrange::{AutoArrange, AutoCopies, Layout, MAX_AUTO_COPIES};
use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::nodes::Tree;
use kurbo::Rect;

use super::layout::{Arranged, Member, arrange, grid_layout, pack_layout};
use super::pass::{self, Prepared, Unit, touches, zone};
use crate::commands::object::copy_unit_in;
use crate::commands::{normalize_deg, placed_bounds_or_center};
use crate::cutgeom::Knife;
use crate::earlier::around::Around;
use crate::offset::links::remap_copies;
use crate::placement::AUTO_TURN_DEG;

/// Why a copy of an Auto-copy group cannot be deleted or taken out.
pub const COPIES_SELF: &str =
    "The Auto-copy group makes its copies itself. Set a count or change the frame.";

/// The units of an Auto-copy group (`units`, in group order) that stay
/// when it holds `want`, in group order, and those that go, last first:
/// copies go from the end, never the source `src`. The count pass and
/// the window's resize preview both split this way.
pub fn split_units(
    mut units: Vec<ObjectId>,
    src: ObjectId,
    want: usize,
) -> (Vec<ObjectId>, Vec<ObjectId>) {
    let mut gone = Vec::new();
    while units.len() > want {
        let Some(i) = units.iter().rposition(|u| *u != src) else {
            break;
        };
        gone.push(units.remove(i));
    }
    (units, gone)
}

/// Why nothing in an Auto-copy group can be broken apart, the whole
/// group included: the parts would take the place of a copy.
pub const BREAK_IN_COPY: &str = "Break apart does not work inside an Auto-copy group. Turn the group into a normal group first.";

/// Why nothing else can go into an Auto-copy group.
pub const ONLY_OWN: &str = "An Auto-copy group only holds copies of its own object.";

/// Why the copies of an Auto-copy group cannot be unlinked or linked anew.
pub const LINKS_STAY: &str = "The copies of an Auto-copy group stay linked. Turn it into a normal group or ungroup it first to unlink them.";

/// Why a count above the limit is refused.
pub const TOO_MANY: &str = "An Auto-copy group holds at most 500 copies.";

/// What the inspector says when "as many as fit" stopped at the limit.
pub const LIMIT_NOTE: &str = "Filled to the limit of 500 copies.";

/// Why an Auto-copy group cannot be made from the selection.
pub const ONE_UNIT: &str = "Select one object or one group first.";

/// Why a whole copy of a group source cannot be turned, mirrored or
/// scaled, and one object inside it cannot be moved or changed about
/// another point than its centre (such as a scale with another anchor).
pub const UNIT_SHAPE: &str = "The objects inside a copy keep their places. Change one object about its own centre, and every copy follows. To change a whole copy, turn the group into a normal group first.";

/// Why a test pattern or an outline cannot be the source.
pub const NOT_THIS_KIND: &str = "Test patterns and outlines cannot be copied this way.";

/// Why an Auto-copy group cannot be the source of another one.
pub const COPY_IN_COPY: &str = "An Auto-copy group cannot go into another Auto-copy group.";

/// Why a group that holds linked copies of each other cannot be the
/// source of an Auto-copy group: every copy keeps one set per object of
/// the source, so two objects of one set would turn and hide as one.
pub const LINKED_TWINS: &str =
    "This group holds linked copies of each other. Unlink them first, or copy a single object.";

/// Why an Auto-arrange group cannot be the source of an Auto-copy group.
pub const ARRANGE_IN_COPY: &str = "An Auto-arrange group cannot go into an Auto-copy group.";

/// The answer of [`fill`]: how many units fit, and whether the search
/// stopped at [`MAX_AUTO_COPIES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fill {
    pub count: u32,
    pub filled_to_limit: bool,
}

/// The units of an Auto-copy group: how many, whether that is the limit
/// reached by "as many as fit", and their places. The keys of `arranged`
/// are unit indices 0..count in group order.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyPlan {
    pub count: u32,
    pub filled_to_limit: bool,
    pub arranged: Arranged<u32>,
}

#[cfg(test)]
thread_local! {
    /// The `pack_layout` and `grid_layout` runs [`fill`] made on this thread.
    static LAYOUT_RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Counts one layout run of [`fill`] (in tests only).
fn counted() {
    #[cfg(test)]
    LAYOUT_RUNS.with(|c| c.set(c.get() + 1));
}

/// `count` units, each the size of `source`.
fn units(source: &Member<ObjectId>, count: u32) -> Vec<Member<u32>> {
    (0..count)
        .map(|k| Member {
            key: k,
            size: source.size,
            turned_size: source.turned_size,
        })
        .collect()
}

/// The obstacles that can change the layout of `settings`' frame: those
/// that touch its zone (the frame grown by the spacing).
fn near(settings: &AutoArrange, obstacles: &[Rect]) -> Vec<Rect> {
    let z = zone(settings);
    obstacles
        .iter()
        .copied()
        .filter(|o| touches(*o, z))
        .collect()
}

/// As many units like `source` as fit the frame of `settings`, at least 1
/// and at most [`MAX_AUTO_COPIES`]; `settings.copies` is not looked at.
/// `obstacles` are filtered like for [`arrange`] (empty when Arrange
/// around others is off).
///
/// Pack tight packs [`MAX_AUTO_COPIES`] alike units once: alike boxes take
/// their spots in key order and the free space only shrinks, so the number
/// placed is the number that counting up from 1 finds. Grid bisects on
/// "all n fit" (at most 11 layouts): the answer n always fits (or is 1)
/// and n + 1 does not (or n is the limit). Where fitting only grows with
/// n, as with no obstacle near or with Left and Top, that is the count
/// that counting up finds.
pub fn fill(settings: &AutoArrange, source: &Member<ObjectId>, obstacles: &[Rect]) -> Fill {
    let near = near(settings, obstacles);
    fill_near(settings, source, &near)
}

/// [`fill`] with the obstacles already cut down to the zone.
fn fill_near(settings: &AutoArrange, source: &Member<ObjectId>, near: &[Rect]) -> Fill {
    let members = units(source, MAX_AUTO_COPIES);
    let (frame, spacing) = (settings.frame, settings.spacing_mm);
    let limit = |count: u32| Fill {
        count,
        filled_to_limit: count == MAX_AUTO_COPIES,
    };
    match settings.layout {
        Layout::Pack => {
            counted();
            let placed = pack_layout(frame, spacing, settings.allow_turning, &members, near)
                .places
                .len();
            limit((placed as u32).clamp(1, MAX_AUTO_COPIES))
        }
        Layout::Grid => {
            let fits = |n: u32| {
                counted();
                grid_layout(
                    frame,
                    spacing,
                    settings.across,
                    settings.down,
                    &members[..n as usize],
                    near,
                )
                .overflow
                .is_empty()
            };
            if !fits(1) {
                return limit(1);
            }
            if fits(MAX_AUTO_COPIES) {
                return limit(MAX_AUTO_COPIES);
            }
            let (mut lo, mut hi) = (1, MAX_AUTO_COPIES);
            while hi - lo > 1 {
                let mid = (lo + hi) / 2;
                if fits(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            limit(lo)
        }
    }
}

/// The units of an Auto-copy group with `settings`: its set count, or
/// [`fill`] when none is set, arranged with the obstacles near the frame.
/// A unit that does not fit is in the overflow.
pub fn plan(settings: &AutoArrange, source: &Member<ObjectId>, obstacles: &[Rect]) -> CopyPlan {
    let near = near(settings, obstacles);
    let set = settings.copies.as_ref().and_then(|c| c.count);
    let (count, filled_to_limit) = match set {
        Some(n) => (n.clamp(1, MAX_AUTO_COPIES), false),
        None => {
            let f = fill_near(settings, source, &near);
            (f.count, f.filled_to_limit)
        }
    };
    CopyPlan {
        count,
        filled_to_limit,
        arranged: arrange(settings, &units(source, count), &near),
    }
}

/// The count badge next to the pointer: "1 copy", "12 copies", "500
/// copies, the limit", "9 copies, 2 don't fit".
pub fn badge(plan: &CopyPlan) -> String {
    let n = plan.count;
    let copies = if n == 1 {
        "1 copy".to_string()
    } else {
        format!("{n} copies")
    };
    match plan.arranged.overflow.len() {
        0 if plan.filled_to_limit => format!("{copies}, the limit"),
        0 => copies,
        1 => format!("{copies}, 1 doesn't fit"),
        left => format!("{copies}, {left} don't fit"),
    }
}

/// The input of the window's frame tool for a new Auto-copy group of
/// `source` (an object or a plain group): the source's one layout member
/// and, as obstacles, every visible object but the source's objects and
/// outlines of them, and `earlier` cuts. `None` when the source is hidden or has no box.
pub fn prepare_source(
    doc: &Document,
    source: ObjectId,
    knife: Knife,
    earlier: &Around,
) -> Option<Prepared> {
    let objects = doc.tree().leaves_of(source);
    let unit = Unit {
        key: source,
        children: vec![source],
        objects: objects.clone(),
    };
    let member = pass::member(doc, &unit, false, knife)?;
    // A new group has this spacing.
    let spacing = flatcraft_core::auto_arrange::DEFAULT_SPACING_MM;
    let earlier = earlier.obstacles_for(doc, &objects, spacing);
    let inside: BTreeSet<ObjectId> = objects.into_iter().collect();
    let mut obstacles = pass::obstacles_except(doc, &inside, knife, None);
    obstacles.extend(earlier);
    Some(Prepared {
        members: vec![member],
        obstacles,
    })
}

/// Why `unit` (an object or a group) cannot be the source of an Auto-copy
/// group, or `None` when it can: a test pattern, an outline on its own, a
/// group that holds a test pattern or an outline with a source outside it
/// ([`NOT_THIS_KIND`]), a group that is or holds an Auto-copy or
/// Auto-arrange group, and a group that holds two linked copies of each
/// other ([`LINKED_TWINS`]).
pub fn source_refusal(doc: &Document, unit: ObjectId) -> Option<&'static str> {
    source_refusal_in(&doc.tree(), unit, |id| {
        doc.get(id).map(|o| SourceLeaf {
            test_pattern: o.test_pattern.is_some(),
            offset: o.offset.as_ref(),
            link_group: o.link_group.map(|g| g.0),
        })
    })
}

/// What [`source_refusal_in`] reads of one object.
#[derive(Debug, Clone, Copy)]
pub struct SourceLeaf<'a> {
    /// It is a test pattern.
    pub test_pattern: bool,
    /// Its outline settings, when it is a linked outline.
    pub offset: Option<&'a flatcraft_core::offset::Offset>,
    /// Its set of linked copies.
    pub link_group: Option<u64>,
}

/// [`source_refusal`] for `unit` of `tree`, with `leaf` giving what it
/// reads of each object; the window asks it with its own view of the
/// objects.
pub fn source_refusal_in<'a>(
    tree: &Tree,
    unit: ObjectId,
    leaf: impl Fn(ObjectId) -> Option<SourceLeaf<'a>>,
) -> Option<&'static str> {
    let held = |copy: bool| {
        tree.groups().iter().any(|g| {
            g.auto_arrange
                .as_ref()
                .is_some_and(|a| a.copies.is_some() == copy)
                && tree.within(g.id, unit)
        })
    };
    if held(true) {
        return Some(COPY_IN_COPY);
    }
    if held(false) {
        return Some(ARRANGE_IN_COPY);
    }
    let objects: BTreeSet<ObjectId> = tree.leaves_of(unit).into_iter().collect();
    let leaves: Vec<SourceLeaf> = objects.iter().filter_map(|id| leaf(*id)).collect();
    let wrong = leaves.iter().any(|o| {
        o.test_pattern
            || o.offset
                .is_some_and(|f| f.sources.iter().any(|s| !objects.contains(&s.object)))
    });
    if wrong {
        return Some(NOT_THIS_KIND);
    }
    let mut sets = BTreeSet::new();
    let twins = leaves
        .iter()
        .filter_map(|o| o.link_group)
        .any(|set| !sets.insert(set));
    twins.then_some(LINKED_TWINS)
}

/// True when "as many as fit" stopped at [`MAX_AUTO_COPIES`]: no count is
/// set and the group holds that many `members` (units).
pub fn filled_to_limit(a: &AutoArrange, members: usize) -> bool {
    a.copies.is_some_and(|c| c.count.is_none()) && members == MAX_AUTO_COPIES as usize
}

/// The objects within Auto-copy group `g`, grouped by their set of linked
/// copies (`link_group`): each list in group order with the source's
/// object first. An object in no set is a list of its own. The lists come
/// in the order of their first object.
#[cfg(test)]
pub(crate) fn counterparts(doc: &Document, g: ObjectId) -> Vec<Vec<ObjectId>> {
    counterparts_in(doc, &doc.tree(), &positions(doc), g)
}

/// [`counterparts`] with the tree of `doc` and its [`positions`].
fn counterparts_in(
    doc: &Document,
    tree: &Tree,
    at: &HashMap<ObjectId, usize>,
    g: ObjectId,
) -> Vec<Vec<ObjectId>> {
    let source = doc
        .group_node(g)
        .and_then(|n| n.auto_arrange.as_ref())
        .and_then(|a| a.copies)
        .map(|c| tree.leaves_of(c.source))
        .unwrap_or_default();
    let rest = tree
        .leaves_of(g)
        .into_iter()
        .filter(|l| !source.contains(l));
    let mut out: Vec<Vec<ObjectId>> = Vec::new();
    let mut set_at: BTreeMap<u64, usize> = BTreeMap::new();
    for id in source.iter().copied().chain(rest) {
        let set = at.get(&id).and_then(|i| doc.objects[*i].link_group);
        match set.and_then(|s| set_at.get(&s.0)) {
            Some(&i) => out[i].push(id),
            None => {
                if let Some(s) = set {
                    set_at.insert(s.0, out.len());
                }
                out.push(vec![id]);
            }
        }
    }
    out
}

/// Where each object of `doc` sits in `doc.objects`: one look-up table
/// instead of a scan per id.
fn positions(doc: &Document) -> HashMap<ObjectId, usize> {
    doc.objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id, i))
        .collect()
}

/// What [`sync_count`] did.
pub(crate) struct Synced {
    /// The boxes of the copies it removed.
    pub removed: Vec<Rect>,
    /// True when it removed or added copies (the tree changed).
    pub changed: bool,
    /// The obstacles near the frame, when the count search looked for them
    /// (only earlier cuts when Arrange around others is off): the arrange that follows
    /// uses them, since the copies made or removed are none of them.
    pub obstacles: Option<Vec<Rect>>,
}

/// Makes Auto-copy group `g` hold the units it should: its set count, or
/// as many as fit its frame. `tree` and `units` are those of `doc` now.
/// Removes the last copies in group order (never the source) with all
/// their objects and nested groups, or adds copies of the source with
/// `copy_unit`; each object of a copy is a linked copy of its counterpart
/// in the source (an object of the source in no set gets a new one), and
/// an outline in a copy follows its own sources. The new copies sit on
/// the source; the arrange then places them. Changes nothing for any
/// other group, and while the source is hidden or has no box.
pub(crate) fn sync_count(
    doc: &mut Document,
    g: ObjectId,
    tree: &Tree,
    units: &[Unit],
    knife: Knife,
    earlier: &Around,
) -> Synced {
    let mut done = Synced {
        removed: Vec::new(),
        changed: false,
        obstacles: None,
    };
    let Some(c) = doc
        .group_node(g)
        .and_then(|n| n.auto_arrange.as_ref())
        .and_then(|a| a.copies)
    else {
        return done;
    };
    let Some(member) = pass::source_member(doc, g, units, knife) else {
        return done;
    };
    let want = match c.count {
        Some(n) => n.clamp(1, MAX_AUTO_COPIES),
        None => {
            let Some(a) = doc.group_node(g).and_then(|n| n.auto_arrange.as_ref()) else {
                return done;
            };
            let mut near = if a.around_others {
                let inside: BTreeSet<ObjectId> = tree.leaves_of(g).into_iter().collect();
                pass::obstacles_except(doc, &inside, knife, Some(zone(a)))
            } else {
                Vec::new()
            };
            near.extend(earlier.of_group(doc, tree, g));
            let count = fill(a, &member, &near).count;
            done.obstacles = Some(near);
            count
        }
    } as usize;
    let src = c.source;
    let (children, gone_units) = split_units(tree.children(Some(g)), src, want);
    let mut gone: BTreeSet<ObjectId> = BTreeSet::new();
    for u in &gone_units {
        let objects = tree.leaves_of(*u);
        done.removed.extend(pass::unit_box(doc, &objects, knife));
        gone.extend(objects);
    }
    if !gone_units.is_empty() {
        doc.objects.retain(|o| !gone.contains(&o.id));
        doc.groups
            .retain(|n| !gone_units.iter().any(|u| tree.within(n.id, *u)));
        if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
            a.turned.retain(|c| !gone_units.contains(c));
            a.overflow.retain(|c| !gone_units.contains(c));
        }
        done.changed = true;
    }
    if children.len() < want {
        add_copies(doc, tree, src, want - children.len());
        done.changed = true;
    }
    done
}

/// Adds `n` copies of unit `src` in its group, each object linked with
/// its counterpart in `src`. `tree` is the tree before the copies: the
/// source's part of it stays the same, so it is built once, not per copy.
fn add_copies(doc: &mut Document, tree: &Tree, src: ObjectId, n: usize) {
    let source = tree.leaves_of(src);
    // One new set per object of the source in no set yet; an outline
    // never joins a set (its copies follow their own sources).
    for id in &source {
        if doc
            .get(*id)
            .is_some_and(|o| o.link_group.is_none() && o.offset.is_none())
        {
            let set = doc.new_group_id();
            if let Some(o) = doc.get_mut(*id) {
                o.link_group = Some(set);
            }
        }
    }
    for _ in 0..n {
        // A copy's objects go to the end of the document, in the order of
        // the source's objects.
        let start = doc.objects.len();
        if copy_unit_in(doc, tree, src, &mut |_| {}).is_err() {
            debug_assert!(false, "the source comes from the document");
            break;
        }
        let copied = doc.objects[start..].iter().map(|o| o.id);
        let pairs: Vec<(ObjectId, ObjectId)> = source.iter().copied().zip(copied).collect();
        remap_copies(doc, &pairs);
        crate::bridge::follow::remap_copies(doc, &pairs);
    }
}

/// Gives every Auto-copy group within one of `units` linked sets of its
/// own: each distinct `link_group` among the group's objects becomes one
/// fresh set, so a copied group never shares its looks with the group it
/// was copied from. Objects in no set stay in none.
pub(crate) fn new_sets(doc: &mut Document, units: &[ObjectId]) {
    if !has_copies(doc) {
        return;
    }
    let tree = doc.tree();
    let groups: Vec<ObjectId> = copy_groups(doc)
        .into_iter()
        .filter(|g| units.iter().any(|u| tree.within(*g, *u)))
        .collect();
    // One counter for the whole call: no id is handed out twice.
    let mut next = doc.new_group_id().0;
    // Each group maps on its own: a set shared by two copied groups
    // becomes one new set in each.
    for g in groups {
        let objects: BTreeSet<ObjectId> = tree.leaves_of(g).into_iter().collect();
        let mut fresh: BTreeMap<u64, u64> = BTreeMap::new();
        for o in doc.objects.iter_mut().filter(|o| objects.contains(&o.id)) {
            if let Some(set) = o.link_group.as_mut() {
                let to = *fresh.entry(set.0).or_insert_with(|| {
                    next += 1;
                    next - 1
                });
                set.0 = to;
            }
        }
    }
}

/// Angles closer than this are the same (float noise of a turn and a
/// turn back), degrees.
const ANGLE_EPS_DEG: f64 = 1e-9;

/// Moves closer than this are the same, mm (float noise of boxes worked
/// out before and after a change).
const MOVE_EPS_MM: f64 = 1e-6;

/// True when `doc` has an Auto-copy group.
pub(crate) fn has_copies(doc: &Document) -> bool {
    doc.groups
        .iter()
        .any(|g| g.auto_arrange.as_ref().is_some_and(|a| a.copies.is_some()))
}

/// The ids of the Auto-copy groups of `doc`, in `doc.groups` order.
fn copy_groups(doc: &Document) -> Vec<ObjectId> {
    doc.groups
        .iter()
        .filter(|g| g.auto_arrange.as_ref().is_some_and(|a| a.copies.is_some()))
        .map(|g| g.id)
        .collect()
}

/// Each object of Auto-copy group `g` of `doc` with its unit (a child of
/// `g`) and whether the group turned that unit by a quarter turn.
fn units_of_objects(
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
) -> BTreeMap<ObjectId, (ObjectId, bool)> {
    let turned: BTreeSet<ObjectId> = doc
        .group_node(g)
        .and_then(|n| n.auto_arrange.as_ref())
        .map(|a| a.turned.iter().copied().collect())
        .unwrap_or_default();
    tree.children(Some(g))
        .into_iter()
        .flat_map(|u| {
            let t = turned.contains(&u);
            tree.leaves_of(u).into_iter().map(move |o| (o, (u, t)))
        })
        .collect()
}

/// What stays alike across a set of linked copies in an Auto-copy group:
/// the own angle (without the group's quarter turn), the mirror and the
/// visible flag.
#[derive(Debug, Clone, Copy)]
struct Pose {
    angle: f64,
    mirror: bool,
    visible: bool,
}

impl Pose {
    fn of(o: &Object, turned: bool) -> Pose {
        let quarter = if turned { AUTO_TURN_DEG } else { 0.0 };
        Pose {
            angle: normalize_deg(o.transform.rotation_deg - quarter),
            mirror: o.transform.mirror,
            visible: o.visible,
        }
    }

    fn same(self, other: Pose) -> bool {
        let d = (self.angle - other.angle).rem_euclid(360.0);
        self.mirror == other.mirror
            && self.visible == other.visible
            && (d <= ANGLE_EPS_DEG || 360.0 - d <= ANGLE_EPS_DEG)
    }
}

/// The centre of what is cut of `o`, as a mirror keeps it in place.
fn box_centre(o: &Object, knife: Knife) -> kurbo::Point {
    placed_bounds_or_center(o, knife).center()
}

/// The placed top-left of the page frame of `o`: the point a new
/// geometry (retrace, reload, relink) keeps in place.
fn anchor_point(o: &Object) -> kurbo::Point {
    o.transform.affine(o.local_bounds) * o.anchor_frame().origin()
}

/// Where the handwriting `o` starts on the mat.
fn starting_point(o: &Object) -> Option<kurbo::Point> {
    let [x, y] = o.handwriting.as_ref()?.baseline;
    Some(o.transform.affine(o.local_bounds) * kurbo::Point::new(x, y))
}

/// True when the own look of an object changed from `b` to `a`: its
/// angle, mirror, scale or geometry frame.
fn new_look(b: &Object, a: &Object) -> bool {
    let (tb, ta) = (b.transform, a.transform);
    tb.rotation_deg != ta.rotation_deg
        || tb.mirror != ta.mirror
        || tb.scale_x != ta.scale_x
        || tb.scale_y != ta.scale_y
        || b.local_bounds != a.local_bounds
        || b.frame != a.frame
}

fn close_to(a: kurbo::Vec2, b: kurbo::Vec2) -> bool {
    (a - b).hypot() <= MOVE_EPS_MM
}

/// True when the object that changed from `b` to `a` was mirrored and
/// kept the centre of its cut box in its unit (as a mirror across its own
/// box does) rather
/// than its centre: its box moved with `unit_move`, the move of the
/// unit's other objects, and its centre did not.
fn kept_box(b: &Object, a: &Object, unit_move: kurbo::Vec2, knife: Knife) -> bool {
    if b.transform.mirror == a.transform.mirror {
        return false;
    }
    let centre = a.transform.center_mm - b.transform.center_mm;
    let boxed = box_centre(a, knife) - box_centre(b, knife);
    !close_to(centre, unit_move) && close_to(boxed, unit_move)
}

/// Keeps the units of every Auto-copy group of `doc` alike after a change
/// from `before`. Per set of linked copies (see [`counterparts`]), the
/// lead is the first object whose own angle (its rotation without the
/// group's quarter turn), mirror or visible flag changed from `before`,
/// else the source's object. Every other object of the set takes the
/// lead's own angle (plus its own unit's quarter turn), mirror and visible
/// flag about its own centre; when the lead kept its cut box in place
/// instead (a mirror does), each keeps its own cut box in place too. So
/// the objects of every unit keep the same places against each other.
/// The arrange that follows places the units.
pub(crate) fn sync_units(doc: &mut Document, before: &Document, knife: Knife) {
    let groups = copy_groups(doc);
    if groups.is_empty() {
        return;
    }
    let (tree, btree) = (doc.tree(), before.tree());
    let (at, bat) = (positions(doc), positions(before));
    for g in groups {
        let now = units_of_objects(doc, &tree, g);
        let was = if btree.is_auto_copy(g) {
            units_of_objects(before, &btree, g)
        } else {
            BTreeMap::new()
        };
        // The objects of each unit now, for the move of a lead's unit.
        let mut unit_objects: BTreeMap<ObjectId, Vec<ObjectId>> = BTreeMap::new();
        for (o, (u, _)) in &now {
            unit_objects.entry(*u).or_default().push(*o);
        }
        let pair = |id: &ObjectId| -> Option<(&Object, &Object)> {
            Some((&before.objects[*bat.get(id)?], &doc.objects[*at.get(id)?]))
        };
        let mut writes: Vec<(ObjectId, Pose, bool)> = Vec::new();
        for set in counterparts_in(doc, &tree, &at, g) {
            if set.len() < 2 {
                continue;
            }
            let changed = |id: &&ObjectId| {
                let (Some((_, t)), Some((_, bt)), Some((b, a))) =
                    (now.get(id), was.get(id), pair(id))
                else {
                    return false;
                };
                !Pose::of(a, *t).same(Pose::of(b, *bt))
            };
            let lead = set.iter().find(changed).unwrap_or(&set[0]);
            let Some(&(lead_unit, lead_turned)) = now.get(lead) else {
                continue;
            };
            let want = Pose::of(&doc.objects[at[lead]], lead_turned);
            // How the lead's unit moved: the move of another of its
            // objects that was there before.
            let unit_move = unit_objects
                .get(&lead_unit)
                .into_iter()
                .flatten()
                .filter(|o| *o != lead)
                .find_map(&pair)
                .map(|(b, a)| a.transform.center_mm - b.transform.center_mm);
            let keep_box = match (unit_move, pair(lead)) {
                (Some(m), Some((b, a))) => kept_box(b, a, m, knife),
                _ => false,
            };
            for id in &set {
                let turned = now.get(id).is_some_and(|(_, t)| *t);
                let Some(&i) = at.get(id) else {
                    continue;
                };
                if !Pose::of(&doc.objects[i], turned).same(want) {
                    writes.push((*id, want, keep_box));
                }
            }
        }
        for (id, want, keep_box) in writes {
            let turned = now.get(&id).is_some_and(|(_, t)| *t);
            let o = &mut doc.objects[at[&id]];
            let old = keep_box.then(|| box_centre(o, knife));
            let quarter = if turned { AUTO_TURN_DEG } else { 0.0 };
            o.transform.rotation_deg = normalize_deg(want.angle + quarter);
            o.transform.mirror = want.mirror;
            o.visible = want.visible;
            if let Some(old) = old {
                let d = old - box_centre(o, knife);
                o.transform.center_mm += d;
            }
        }
    }
}

/// Refuses a change from `before` to `doc` that breaks an Auto-copy group
/// whose settings it did not change: the group makes its copies itself
/// and holds only copies of its own object. A change of the frame, the
/// count or a setting (`group.set_auto_copy`, a whole-group scale) and a
/// group made or gone are the group's own and never refused; the source
/// falling to another unit does not count as a setting. `knife` measures
/// cut boxes.
///
/// In order, for each such group:
/// - an object of it deleted, or the source no longer one of its units:
///   [`COPIES_SELF`];
/// - a unit that is new in it: [`ONLY_OWN`];
/// - a unit gone from the document (a whole unit taken out of the group
///   is allowed: the group refills): [`COPIES_SELF`];
/// - in a unit that stayed, an object gone from it ([`COPIES_SELF`]) or
///   new in it ([`ONLY_OWN`]), an object whose set of linked copies
///   changed ([`LINKS_STAY`]);
/// - in a unit of several objects ([`UNIT_SHAPE`]): two or more objects
///   with a new look (angle, mirror, scale or geometry frame), objects
///   without one that did not move alike, or the one with a new look
///   moved against them other than about its centre (a turn or a
///   scale), its cut box centre (only a mirror) or its page frame's corner
///   (only a new geometry: a retrace, reload or relink).
pub(crate) fn guard(before: &Document, doc: &Document, knife: Knife) -> Result<(), &'static str> {
    let groups = copy_groups(before);
    if groups.is_empty() {
        return Ok(());
    }
    let (tree, btree) = (doc.tree(), before.tree());
    let (at, bat) = (positions(doc), positions(before));
    let bridged = has_bridges(before) || has_bridges(doc);
    for g in groups {
        let (Some(b), Some(a)) = (
            before.group_node(g).and_then(|n| n.auto_arrange.as_ref()),
            doc.group_node(g).and_then(|n| n.auto_arrange.as_ref()),
        ) else {
            continue;
        };
        let (Some(bc), Some(ac)) = (b.copies, a.copies) else {
            continue;
        };
        // The source falls to the first unit when it left: not a setting.
        let a = AutoArrange {
            copies: Some(AutoCopies {
                source: bc.source,
                ..ac
            }),
            ..a.clone()
        };
        if !pass::same_settings(b, &a) {
            continue;
        }
        let units_a: BTreeSet<ObjectId> = tree.children(Some(g)).into_iter().collect();
        if units_a.is_empty() {
            continue;
        }
        // Bridges added, changed or removed in the source: the copies go
        // and the pass makes them again ([`rebridge`]).
        if bridged && bridged_source(before, &btree, doc, &tree, g).is_some() {
            continue;
        }
        let units_b: BTreeSet<ObjectId> = btree.children(Some(g)).into_iter().collect();
        let deleted = btree.leaves_of(g).into_iter().any(|o| !at.contains_key(&o));
        if deleted || !units_a.contains(&bc.source) {
            return Err(COPIES_SELF);
        }
        if units_a.difference(&units_b).next().is_some() {
            return Err(ONLY_OWN);
        }
        if units_b.difference(&units_a).any(|u| !doc.has_node(*u)) {
            return Err(COPIES_SELF);
        }
        for u in units_a.intersection(&units_b) {
            let was = btree.leaves_of(*u);
            let now = tree.leaves_of(*u);
            let (was_set, now_set): (BTreeSet<_>, BTreeSet<_>) =
                (was.iter().copied().collect(), now.iter().copied().collect());
            if was_set.difference(&now_set).next().is_some() {
                return Err(COPIES_SELF);
            }
            if now_set.difference(&was_set).next().is_some() {
                return Err(ONLY_OWN);
            }
            let pairs: Vec<(&Object, &Object)> = was
                .iter()
                .filter_map(|id| Some((&before.objects[*bat.get(id)?], &doc.objects[*at.get(id)?])))
                .collect();
            if pairs.iter().any(|(o, n)| o.link_group != n.link_group) {
                return Err(LINKS_STAY);
            }
            if pairs.len() >= 2 && !moved_as_one(&pairs, knife) {
                return Err(UNIT_SHAPE);
            }
        }
    }
    Ok(())
}

/// True when `doc` has a bridge.
fn has_bridges(doc: &Document) -> bool {
    doc.objects.iter().any(|o| o.bridge.is_some())
}

/// The bridges and the other objects of `ids` in `doc`, as sets.
fn bridges_and_shapes(
    doc: &Document,
    ids: Vec<ObjectId>,
) -> (BTreeSet<ObjectId>, BTreeSet<ObjectId>) {
    ids.into_iter()
        .partition(|id| doc.get(*id).is_some_and(|o| o.bridge.is_some()))
}

/// True when the object that went from `b` to `a` looks and lies the same
/// but for a move by `by`.
fn moved_by(b: &Object, a: &Object, by: kurbo::Vec2) -> bool {
    !new_look(b, a)
        && b.visible == a.visible
        && close_to(a.transform.center_mm - b.transform.center_mm, by)
}

/// True when the bridge `b` became `a`: placed, drawn, shown or hidden
/// otherwise.
fn bridge_changed(b: &Object, a: &Object) -> bool {
    let shape = |o: &Object| o.bridge.as_ref().map(|x| (x.points_mm.clone(), x.width_mm));
    b.transform != a.transform || b.visible != a.visible || shape(b) != shape(a)
}

/// The source unit of Auto-copy group `g` in `doc` (its tree `tree`),
/// when a change from `before` (its tree `btree`) changed only bridges in
/// the source: its other objects are the same and moved alike, a bridge
/// in it was added, changed or removed, no unit is new but the source,
/// and every copy is gone or has the same objects but bridges. The
/// source unit is found by its objects, so it may be a new group around
/// them (a host wrapped with its first bridge) or a lone object again
/// (its last bridge gone). `None` for any other change.
fn bridged_source(
    before: &Document,
    btree: &Tree,
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
) -> Option<ObjectId> {
    let bc = before.group_node(g)?.auto_arrange.as_ref()?.copies?;
    let (was_b, was_s) = bridges_and_shapes(before, btree.leaves_of(bc.source));
    let first = *was_s.first()?;
    let src = tree
        .children(Some(g))
        .into_iter()
        .find(|u| tree.within(first, *u))?;
    let (now_b, now_s) = bridges_and_shapes(doc, tree.leaves_of(src));
    if was_s != now_s {
        return None;
    }
    let pairs: Vec<(&Object, &Object)> = was_s
        .iter()
        .map(|id| Some((before.get(*id)?, doc.get(*id)?)))
        .collect::<Option<_>>()?;
    let by = pairs[0].1.transform.center_mm - pairs[0].0.transform.center_mm;
    if !pairs.iter().all(|(b, a)| moved_by(b, a, by)) {
        return None;
    }
    let changed = was_b != now_b
        || now_b.iter().any(|id| {
            before
                .get(*id)
                .zip(doc.get(*id))
                .is_some_and(|(b, a)| bridge_changed(b, a))
        });
    if !changed {
        return None;
    }
    let old: Vec<ObjectId> = btree
        .children(Some(g))
        .into_iter()
        .filter(|u| *u != bc.source)
        .collect();
    if tree
        .children(Some(g))
        .into_iter()
        .any(|u| u != src && !old.contains(&u))
    {
        return None;
    }
    let copies_kept = old.iter().all(|u| {
        let (bridges, shapes) = bridges_and_shapes(before, btree.leaves_of(*u));
        let gone = |id: &ObjectId| doc.get(*id).is_none();
        if shapes.iter().all(gone) && bridges.iter().all(gone) {
            return true;
        }
        shapes.iter().all(|id| {
            tree.within(*id, *u)
                && before
                    .get(*id)
                    .zip(doc.get(*id))
                    .is_some_and(|(b, a)| moved_by(b, a, kurbo::Vec2::ZERO))
        })
    });
    copies_kept.then_some(src)
}

/// After a change from `before` that changed only bridges in the source
/// of an Auto-copy group ([`bridged_source`]), the group's copies go, so
/// the count makes them again from the source with linked copies of its
/// bridges. The source becomes the unit that holds its objects now; a
/// group left around a lone object without bridges dissolves, and the
/// object is the source again.
pub(crate) fn rebridge(doc: &mut Document, before: &Document) {
    if !has_copies(before) || !(has_bridges(before) || has_bridges(doc)) {
        return;
    }
    let btree = before.tree();
    for g in copy_groups(before) {
        let tree = doc.tree();
        if !tree.is_auto_copy(g) {
            continue;
        }
        let Some(src) = bridged_source(before, &btree, doc, &tree, g) else {
            continue;
        };
        let gone: Vec<ObjectId> = tree
            .children(Some(g))
            .into_iter()
            .filter(|u| *u != src)
            .collect();
        let objects: BTreeSet<ObjectId> = gone.iter().flat_map(|u| tree.leaves_of(*u)).collect();
        doc.objects.retain(|o| !objects.contains(&o.id));
        doc.groups
            .retain(|n| !gone.iter().any(|u| tree.within(n.id, *u)));
        let mut source = src;
        if let [only] = tree.children(Some(src)).as_slice()
            && tree.is_leaf(*only)
        {
            doc.set_parent(*only, Some(g));
            doc.groups.retain(|n| n.id != src);
            source = *only;
        }
        if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
            if let Some(c) = a.copies.as_mut() {
                c.source = source;
            }
            a.overflow.retain(|u| !gone.contains(u));
            a.turned.retain(|u| !gone.contains(u));
            for t in a.turned.iter_mut().filter(|t| **t == src) {
                *t = source;
            }
        }
    }
}

/// True when the objects of one unit (before and after, in the order of
/// `before`) still lie the same against each other: at most one has a new
/// look, the others moved alike, and that one kept its centre, its cut
/// box centre or its page frame's corner where they moved it.
fn moved_as_one(pairs: &[(&Object, &Object)], knife: Knife) -> bool {
    let (changed, still): (Vec<_>, Vec<_>) = pairs.iter().partition(|(b, a)| new_look(b, a));
    let centre_move = |(b, a): &(&Object, &Object)| a.transform.center_mm - b.transform.center_mm;
    let [first, rest @ ..] = still.as_slice() else {
        return false;
    };
    let unit_move = centre_move(first);
    if rest.iter().any(|p| !close_to(centre_move(p), unit_move)) {
        return false;
    }
    match changed.as_slice() {
        [] => true,
        [(b, a)] => {
            let (tb, ta) = (b.transform, a.transform);
            let same_scale = tb.scale_x == ta.scale_x && tb.scale_y == ta.scale_y;
            let new_frame = b.local_bounds != a.local_bounds || b.frame != a.frame;
            // Each point only for the change that keeps it: a mirror its
            // cut box, a new geometry (retrace, reload, relink) its page
            // corner, new words its text's alignment point. A scale keeps
            // only the centre, as its linked copies do.
            let mirrored = tb.mirror != ta.mirror && same_scale && !new_frame;
            let regeometry = new_frame && same_scale;
            let words_kept = || {
                a.text.is_some()
                    && close_to(
                        crate::text::anchor_on_mat(a) - crate::text::anchor_on_mat(b),
                        unit_move,
                    )
            };
            // New writing keeps its starting point, and its scale goes back
            // to 1.
            let written = || {
                a.handwriting != b.handwriting
                    && tb.rotation_deg == ta.rotation_deg
                    && tb.mirror == ta.mirror
                    && starting_point(a)
                        .zip(starting_point(b))
                        .is_some_and(|(a, b)| close_to(a - b, unit_move))
            };
            close_to(centre_move(&(b, a)), unit_move)
                || written()
                || (regeometry && close_to(anchor_point(a) - anchor_point(b), unit_move))
                || (regeometry && words_kept())
                || (mirrored && close_to(box_centre(a, knife) - box_centre(b, knife), unit_move))
        }
        _ => false,
    }
}

/// Each Auto-copy group of `doc` whose objects `selection` holds all, with
/// those objects.
pub(crate) fn whole_selected(
    doc: &Document,
    selection: &BTreeSet<ObjectId>,
) -> Vec<(ObjectId, Vec<ObjectId>)> {
    if selection.is_empty() || !has_copies(doc) {
        return Vec::new();
    }
    let tree = doc.tree();
    doc.groups
        .iter()
        .filter(|g| tree.is_auto_copy(g.id))
        .filter_map(|g| {
            let objects = tree.leaves_of(g.id);
            (!objects.is_empty() && objects.iter().all(|o| selection.contains(o)))
                .then_some((g.id, objects))
        })
        .collect()
}

/// Selects the objects of each group of `whole` (from [`whole_selected`]
/// before a change) as they are now, when `selection` still holds every
/// one of its old objects that is left: copies that came with the change
/// join the selection, so the group stays selected whole.
pub(crate) fn select_whole(
    doc: &Document,
    whole: &[(ObjectId, Vec<ObjectId>)],
    selection: &mut BTreeSet<ObjectId>,
) {
    if whole.is_empty() {
        return;
    }
    let tree = doc.tree();
    for (g, old) in whole {
        if !tree.is_auto_copy(*g) {
            continue;
        }
        let kept = old
            .iter()
            .filter(|o| doc.get(**o).is_some())
            .all(|o| selection.contains(o));
        if kept {
            selection.extend(tree.leaves_of(*g));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::placement::PACK_ORDER_RUNS;
    use flatcraft_core::auto_arrange::{Across, AutoCopies, Down};
    use kurbo::Size;

    fn member(w: f64, h: f64, turning: bool) -> Member<ObjectId> {
        Member {
            key: ObjectId(1),
            size: Size::new(w, h),
            turned_size: turning.then(|| Size::new(h, w)),
        }
    }

    fn settings(frame: Rect, layout: Layout, spacing: f64) -> AutoArrange {
        AutoArrange {
            layout,
            spacing_mm: spacing,
            ..AutoArrange::new(frame)
        }
    }

    fn frame(w: f64, h: f64) -> Rect {
        Rect::new(10.0, 20.0, 10.0 + w, 20.0 + h)
    }

    /// A 30x30 box inside `f`, 3 mm in from its left and 5 mm from its top.
    fn the_box(f: Rect) -> Rect {
        Rect::from_origin_size((f.x0 + 3.0, f.y0 + 5.0), (30.0, 30.0))
    }

    fn overflows(s: &AutoArrange, m: &Member<ObjectId>, obstacles: &[Rect], n: u32) -> bool {
        !arrange(s, &units(m, n), obstacles).overflow.is_empty()
    }

    /// The reference: count up from 1 until one more does not fit.
    fn count_up(s: &AutoArrange, m: &Member<ObjectId>, obstacles: &[Rect]) -> u32 {
        let mut last = 1;
        for n in 1..=MAX_AUTO_COPIES {
            if overflows(s, m, obstacles, n) {
                break;
            }
            last = n;
        }
        last
    }

    const FRAMES: [(f64, f64); 3] = [(100.0, 100.0), (37.0, 83.0), (250.0, 40.0)];

    fn members() -> [Member<ObjectId>; 3] {
        [
            member(20.0, 10.0, true),
            member(20.0, 10.0, false),
            member(9.5, 9.5, true),
        ]
    }

    fn runs() -> (u64, u64) {
        (
            LAYOUT_RUNS.with(std::cell::Cell::get),
            PACK_ORDER_RUNS.with(std::cell::Cell::get),
        )
    }

    #[test]
    fn pack_counts_like_counting_up() {
        for (w, h) in FRAMES {
            let f = frame(w, h);
            for m in members() {
                for spacing in [0.0, 5.0] {
                    let s = settings(f, Layout::Pack, spacing);
                    for obstacles in [vec![], vec![the_box(f)]] {
                        assert_eq!(
                            fill(&s, &m, &obstacles).count,
                            count_up(&s, &m, &obstacles),
                            "{w}x{h} {m:?} spacing {spacing} {obstacles:?}"
                        );
                    }
                }
            }
        }
    }

    const ACROSS: [Across; 4] = [Across::Left, Across::Centre, Across::Right, Across::Spread];
    const DOWN: [Down; 4] = [Down::Top, Down::Middle, Down::Bottom, Down::Spread];

    fn grid(f: Rect, spacing: f64, across: Across, down: Down) -> AutoArrange {
        AutoArrange {
            across,
            down,
            ..settings(f, Layout::Grid, spacing)
        }
    }

    #[test]
    fn grid_counts_like_counting_up_where_fitting_only_grows() {
        for (w, h) in FRAMES {
            let f = frame(w, h);
            for m in members() {
                for spacing in [0.0, 5.0] {
                    for across in ACROSS {
                        for down in DOWN {
                            let s = grid(f, spacing, across, down);
                            assert_eq!(
                                fill(&s, &m, &[]).count,
                                count_up(&s, &m, &[]),
                                "{w}x{h} {m:?} spacing {spacing} {across:?} {down:?}"
                            );
                        }
                    }
                    let s = grid(f, spacing, Across::Left, Down::Top);
                    let obstacles = [the_box(f)];
                    assert_eq!(
                        fill(&s, &m, &obstacles).count,
                        count_up(&s, &m, &obstacles),
                        "{w}x{h} {m:?} spacing {spacing} Left Top with the box"
                    );
                }
            }
        }
    }

    #[test]
    fn grid_with_an_obstacle_finds_a_count_where_one_more_does_not_fit() {
        for (w, h) in FRAMES {
            let f = frame(w, h);
            let obstacles = [the_box(f)];
            for m in members() {
                for spacing in [0.0, 5.0] {
                    for across in ACROSS {
                        for down in DOWN {
                            let s = grid(f, spacing, across, down);
                            let n = fill(&s, &m, &obstacles).count;
                            let why = format!("{w}x{h} {m:?} {spacing} {across:?} {down:?}: {n}");
                            assert!(n == 1 || !overflows(&s, &m, &obstacles, n), "{why}");
                            assert!(
                                n == MAX_AUTO_COPIES || overflows(&s, &m, &obstacles, n + 1),
                                "{why}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn nothing_fits_keeps_one_in_overflow() {
        let m = member(50.0, 50.0, true);
        for layout in [Layout::Pack, Layout::Grid] {
            let p = plan(&settings(frame(20.0, 20.0), layout, 5.0), &m, &[]);
            assert_eq!(p.count, 1, "{layout:?}");
            assert!(!p.filled_to_limit);
            assert_eq!(p.arranged.overflow, vec![0], "{layout:?}");
            assert_eq!(badge(&p), "1 copy, 1 doesn't fit");
        }
    }

    #[test]
    fn a_big_frame_fills_to_the_limit() {
        let m = member(5.0, 5.0, true);
        for layout in [Layout::Pack, Layout::Grid] {
            let s = settings(frame(1000.0, 1000.0), layout, 5.0);
            assert_eq!(
                fill(&s, &m, &[]),
                Fill {
                    count: 500,
                    filled_to_limit: true
                }
            );
            let p = plan(&s, &m, &[]);
            assert!(p.arranged.overflow.is_empty());
            assert_eq!(badge(&p), "500 copies, the limit");
        }
    }

    #[test]
    fn a_count_is_kept_and_the_rest_overflows() {
        let m = member(20.0, 20.0, true);
        for layout in [Layout::Pack, Layout::Grid] {
            let mut s = settings(frame(60.0, 40.0), layout, 0.0);
            assert_eq!(fill(&s, &m, &[]).count, 6, "{layout:?}");
            s.copies = Some(AutoCopies {
                source: ObjectId(1),
                count: Some(9),
            });
            let p = plan(&s, &m, &[]);
            assert_eq!(p.count, 9);
            assert!(!p.filled_to_limit);
            assert_eq!(p.arranged.overflow.len(), 3);
            assert_eq!(p.arranged.places.len(), 9, "overflow row included");
            assert_eq!(badge(&p), "9 copies, 3 don't fit");
        }
    }

    #[test]
    fn a_frame_exactly_one_copy_big_holds_one() {
        for layout in [Layout::Pack, Layout::Grid] {
            for spacing in [0.0, 5.0] {
                for turning in [true, false] {
                    let m = member(20.0, 10.0, turning);
                    let s = settings(frame(20.0, 10.0), layout, spacing);
                    let why = format!("{layout:?} spacing {spacing} turning {turning}");
                    assert_eq!(fill(&s, &m, &[]).count, 1, "{why}");
                    let p = plan(&s, &m, &[]);
                    assert_eq!(p.count, 1, "{why}");
                    assert!(p.arranged.overflow.is_empty(), "{why}");
                }
            }
        }
    }

    #[test]
    fn counterparts_pair_by_linked_set_not_by_place() {
        use flatcraft_core::document::{GroupId, JobSettings, Source};
        let mut doc = Document::new(JobSettings::single(
            String::new(),
            String::new(),
            String::new(),
        ));
        let mut add = |set: Option<u64>| {
            let id = doc.add(
                "r".into(),
                Source::Svg {
                    name: "r".into(),
                    bytes: Vec::new().into(),
                },
                Vec::new(),
            );
            doc.get_mut(id).unwrap().link_group = set.map(GroupId);
            id
        };
        // A copy listed before the source, its objects in the other order.
        let (c2, c1) = (add(Some(2)), add(Some(1)));
        let (s1, s2, alone) = (add(Some(1)), add(Some(2)), add(None));
        let copy = doc.group(&[c2, c1], "Copy".into());
        let source = doc.group(&[s1, s2, alone], "Source".into());
        let mut a = AutoArrange::new(Rect::new(0.0, 0.0, 10.0, 10.0));
        a.copies = Some(flatcraft_core::auto_arrange::AutoCopies {
            source,
            count: None,
        });
        let g = doc.group_auto(&[copy, source], "Group 1".into(), a);
        assert_eq!(
            counterparts(&doc, g),
            vec![vec![s1, c1], vec![s2, c2], vec![alone]]
        );
    }

    #[test]
    fn the_badge_counts() {
        let p = |count, overflow: Vec<u32>| CopyPlan {
            count,
            filled_to_limit: false,
            arranged: Arranged {
                places: Vec::new(),
                overflow,
            },
        };
        assert_eq!(badge(&p(1, vec![])), "1 copy");
        assert_eq!(badge(&p(12, vec![])), "12 copies");
        assert_eq!(badge(&p(9, vec![8])), "9 copies, 1 doesn't fit");
        assert_eq!(badge(&p(9, vec![7, 8])), "9 copies, 2 don't fit");
    }

    #[test]
    fn far_obstacles_are_not_looked_at() {
        let m = member(12.0, 7.0, true);
        let f = frame(100.0, 80.0);
        let far: Vec<Rect> = (0..1000)
            .map(|i| Rect::from_origin_size((5000.0 + 20.0 * f64::from(i), 3000.0), (10.0, 10.0)))
            .collect();
        for layout in [Layout::Pack, Layout::Grid] {
            let s = settings(f, layout, 5.0);
            assert_eq!(plan(&s, &m, &far), plan(&s, &m, &[]), "{layout:?}");
            assert_eq!(near(&s, &far), Vec::<Rect>::new());
        }
        // One near box among them is kept.
        let mut some = far.clone();
        some.push(the_box(f));
        assert_eq!(
            near(&settings(f, Layout::Pack, 5.0), &some),
            vec![the_box(f)]
        );
    }

    #[test]
    fn one_search_on_500_members_stays_small() {
        let m = member(5.0, 5.0, true);
        let s = settings(frame(1000.0, 1000.0), Layout::Pack, 5.0);
        let (l0, p0) = runs();
        assert!(fill(&s, &m, &[]).filled_to_limit);
        let (l1, p1) = runs();
        assert_eq!((l1 - l0, p1 - p0), (1, 1), "one layout, one pack order");

        // The limit, and a count in the middle that bisects.
        for f in [frame(1000.0, 1000.0), frame(160.0, 150.0)] {
            let s = settings(f, Layout::Grid, 5.0);
            let (l0, _) = runs();
            let n = fill(&s, &m, &[]).count;
            let (l1, _) = runs();
            assert!(l1 - l0 <= 11, "{} grid layouts for {n}", l1 - l0);
        }
        let n = fill(&settings(frame(160.0, 150.0), Layout::Grid, 5.0), &m, &[]).count;
        assert_eq!(n, 240, "16 across, 15 down");
    }
}
