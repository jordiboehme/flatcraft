//! Group commands: put objects together so they act as one object
//! (`object.group`), take them apart again (`object.ungroup`), and move
//! objects into or out of a group (`object.move_to_group`, the Objects
//! panel's drag). See [`flatcraft_core::nodes`].

use flatcraft_core::document::ObjectId;
use serde::Deserialize;
use serde_json::{Value, json};

use kurbo::Vec2;

use super::object::MAX_NAME_CHARS;
use super::{check_node, command, ids_json, object_mut, resolve_units, translate, unit_leaves};
use crate::auto_group::nesting_refusal;
use crate::offset::links::redirect;
use crate::session::{CommandError, Origin, Session};

/// Why Group cannot run on `units` (what moves as one), or `None` when it
/// can. The window dims its Group items with this text.
pub fn group_refusal(units: usize) -> Option<&'static str> {
    (units < 2).then_some("Select 2 or more objects first.")
}

/// What Ungroup does with `units`: the groups it dissolves and the objects
/// (or nested groups) it takes out of their group. The window names its
/// Ungroup item after this ("Ungroup", "Remove 2 objects from group").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UngroupPlan {
    /// Whole groups: they dissolve, their members go one level up.
    pub dissolve: Vec<ObjectId>,
    /// Things picked inside a group: they leave it for its parent.
    pub release: Vec<ObjectId>,
}

impl UngroupPlan {
    /// The plan for `units` in the group tree `tree`.
    pub fn of(tree: &flatcraft_core::nodes::Tree, units: &[ObjectId]) -> Self {
        let mut plan = Self::default();
        for u in units {
            if tree.is_group(*u) {
                plan.dissolve.push(*u);
            } else if tree.parent(*u).is_some() {
                plan.release.push(*u);
            }
        }
        plan
    }

    pub fn is_empty(&self) -> bool {
        self.dissolve.is_empty() && self.release.is_empty()
    }

    /// The name of the Ungroup item: "Ungroup" for whole groups, "Remove
    /// 2 objects from group" for objects picked inside one.
    pub fn title(&self) -> String {
        match (self.dissolve.is_empty(), self.release.len()) {
            (true, 1) => "Remove 1 object from group".into(),
            (true, n) if n > 1 => format!("Remove {n} objects from group"),
            _ => "Ungroup".into(),
        }
    }
}

/// Why Ungroup cannot run: nothing selected is a group or in one.
pub const UNGROUP_REFUSAL: &str = "Select a group first.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// The group's name; default "Group N".
    pub name: Option<String>,
}

pub(super) fn clean_name(name: &str) -> Result<String, CommandError> {
    let name = name.trim().to_string();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.chars().any(char::is_control)
    {
        return Err(CommandError::InvalidParams(format!(
            "name must be one line of plain text, 1 to {MAX_NAME_CHARS} characters"
        )));
    }
    Ok(name)
}

fn run_group(s: &mut Session, p: GroupParams, _: Origin) -> Result<Value, CommandError> {
    let (leaves, units) = resolve_units(s, &p.ids)?;
    if let Some(why) = group_refusal(units.len()) {
        return Err(CommandError::InvalidParams(format!(
            "{why} A group needs 2 or more objects or groups; a whole group counts as one."
        )));
    }
    crate::steps::check_same_step(&s.doc().document, &units)?;
    let name = match &p.name {
        Some(n) => clean_name(n)?,
        None => s.doc().document.new_group_name(),
    };
    let st = s.doc_mut();
    let id = st.document.group(&units, name);
    st.selection = leaves.into_iter().collect();
    Ok(json!({ "group_id": id.0, "ids": ids_json(&units) }))
}

command!(
    ObjectGroup,
    id: "object.group",
    title: "Group",
    mutates: true,
    params: GroupParams,
    run: run_group,
    description: "Puts objects together in a new group, in one undo step (the window's Group, Cmd+G or Ctrl+G). A group acts as one object: it is selected, moved, scaled, turned, mirrored, aligned, distributed, packed by arrange.auto, duplicated, deleted and hidden as a whole, and the weed box per object puts one box around it. Every member keeps its own geometry, cut settings, visibility and place on the mat: grouping moves nothing, and is not the same as linked copies (object.copies). ids are objects or groups (a group id stands for the whole group); 2 or more of them are needed, a whole group counting as one. Groups can hold groups. The new group goes into the nearest group that holds all of them, or the top level. Objects picked inside an Auto-arrange group (see group.auto_arrange) make a plain group inside it, which that group then places as one piece. Objects picked inside an Auto-copy group (see group.auto_copy) cannot be grouped: refused with \"An Auto-copy group only holds copies of its own object.\" name (optional, one line) defaults to \"Group N\". Objects of different steps (see steps.list) cannot be grouped: refused with \"Objects of different steps cannot be grouped. Move them into one step first.\", and an object cannot join a group of another step that way either (object.move_to_group, object.paste with group_id). Every command that takes object ids takes a group id too. An empty ids list means the current selection; the members become the selection. Returns {group_id, ids (what went into the group)}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UngroupParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
}

fn run_ungroup(s: &mut Session, p: UngroupParams, _: Origin) -> Result<Value, CommandError> {
    let (leaves, units) = resolve_units(s, &p.ids)?;
    let doc = &s.doc().document;
    let plan = UngroupPlan::of(&doc.tree(), &units);
    if plan.is_empty() {
        return Err(CommandError::InvalidParams(format!(
            "{UNGROUP_REFUSAL} None of these objects is a group or in one."
        )));
    }
    let st = s.doc_mut();
    let mut todo = plan.dissolve.clone();
    todo.extend(&plan.release);
    let moved = st.document.ungroup(&todo);
    st.selection = leaves.into_iter().collect();
    Ok(json!({
        "ids": ids_json(&moved),
        "dissolved": ids_json(&plan.dissolve),
        "released": ids_json(&plan.release),
    }))
}

command!(
    ObjectUngroup,
    id: "object.ungroup",
    title: "Ungroup",
    mutates: true,
    params: UngroupParams,
    run: run_ungroup,
    description: "Takes groups apart, in one undo step (the window's Ungroup, Shift+Cmd+G or Shift+Ctrl+G). It works on what ids name: a whole group (its id, or all of its objects) dissolves and its members go one level up, so nested groups stay groups; objects picked inside a group (some, not all of it) leave that group for its parent. A plain group left with fewer than 2 members dissolves too. Nothing moves on the mat; an Auto-arrange group that dissolves leaves its objects where they are, and the ones it turned turn back to their own angle about their box centre. Refuses when none of the ids is a group or in one. An empty ids list means the current selection, which stays selected. Returns {ids (what moved up a level), dissolved (group ids), released (object ids)}. An Auto-copy group (see group.auto_copy) dissolves like any group, and its objects stay linked copies. Its source cannot leave it on its own (\"The Auto-copy group makes its copies itself. Set a count or change the frame.\"), and a copy that is a group cannot be taken apart (\"An Auto-copy group only holds copies of its own object.\").",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveToGroupParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// The group to put them in; leave out (or null) for the top level.
    pub group_id: Option<u64>,
    /// Move them by [dx, dy] mm first, in the same undo step (y down).
    #[schemars(inner(range(min = -10000, max = 10000)))]
    pub moved_by_mm: Option<[f64; 2]>,
}

fn run_move_to_group(
    s: &mut Session,
    p: MoveToGroupParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let (_, units) = resolve_units(s, &p.ids)?;
    let doc = &s.doc().document;
    let target = p.group_id.map(ObjectId);
    if let Some(g) = target {
        check_node(doc, g)?;
        if doc.group_node(g).is_none() {
            return Err(CommandError::InvalidParams(format!(
                "{} is an object, not a group",
                g.0
            )));
        }
        let tree = doc.tree();
        if units.iter().any(|u| tree.within(g, *u)) {
            return Err(CommandError::InvalidParams(
                "a group cannot go into itself or into a group inside it".into(),
            ));
        }
        // No auto group inside another one.
        if (tree.is_auto(g) || tree.auto_of(g).is_some())
            && units.iter().any(|u| tree.holds_auto(*u))
        {
            return Err(CommandError::InvalidParams(
                nesting_refusal(&tree, &units, g).into(),
            ));
        }
    }
    let by = match p.moved_by_mm {
        Some([x, y]) if x.is_finite() && y.is_finite() => Vec2::new(x, y),
        Some(_) => {
            return Err(CommandError::InvalidParams(
                "moved_by_mm must be two numbers".into(),
            ));
        }
        None => Vec2::ZERO,
    };
    let doc = &mut s.doc_mut().document;
    // Into an Auto group, bridges go with their hosts.
    let units = match target {
        Some(g) if doc.tree().is_auto(g) => {
            crate::bridge::units::fold(doc, &units).map_err(CommandError::Refused)?
        }
        _ => units,
    };
    if by != Vec2::ZERO {
        // An outline moves through its sources, as object.move does.
        let leaves: Vec<ObjectId> = units.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
        for id in redirect(doc, &leaves) {
            translate(object_mut(doc, id)?, by);
        }
    }
    for u in &units {
        doc.set_parent(*u, target);
    }
    doc.normalize_groups();
    Ok(json!({
        "ids": ids_json(&units),
        "group_id": target.map(|g| g.0),
        "moved_by_mm": [by.x, by.y],
    }))
}

command!(
    ObjectMoveToGroup,
    id: "object.move_to_group",
    title: "Move to group",
    mutates: true,
    params: MoveToGroupParams,
    run: run_move_to_group,
    description: "Puts objects or groups into the group group_id, or at the top level when group_id is left out, in one undo step (the Objects panel does this when a row is dragged in or out of a group). Nothing moves on the mat, unless moved_by_mm [dx, dy] is given (mm, x right, y down, at most 10000 either way): then they move by it first, in the same undo step, as object.move would move them (the window's drop into an Auto-arrange group's frame and drag out of it do this). Into an Auto-arrange group (see group.auto_arrange) they join it and the group arranges them; out of one they leave it, keep their place, and the ones the group turned turn back to their own angle. A group cannot go into itself or a group inside it. An Auto-arrange group, or a group that holds one, cannot go into an Auto-arrange group or a group inside one: refused with \"An Auto-arrange group cannot go into another Auto-arrange group.\" (an Auto-copy group, or a group that holds one: \"An Auto-copy group cannot go into an Auto-arrange group.\"). A plain group left with fewer than 2 members dissolves. Into an Auto-arrange group, a bridge (see object.add_bridge) goes with the object it holds: an object that moves in alone is wrapped with its bridges in a new plain group, which joins as one member, and a bridge without the object it holds is refused with \"A bridge only goes into an Auto group with the shape it holds.\" An empty ids list means the current selection. Returns {ids (what moved), group_id, moved_by_mm: [dx, dy]}. An Auto-copy group (see group.auto_copy) takes nothing in (\"An Auto-copy group only holds copies of its own object.\") and its source cannot leave it (\"The Auto-copy group makes its copies itself. Set a count or change the frame.\"); a copy taken out stays a linked copy, and the group makes a new one to fill its frame.",
);

// ---------------------------------------------------------------- order

/// Where `object.reorder` moves objects in the stacking order (document
/// order: later objects lie in front, as the canvas draws them and as the
/// visible outline cut mode reads them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReorderTo {
    /// In front of everything.
    Front,
    /// One step forward: in front of the next object (or whole group).
    Forward,
    /// One step back: behind the object (or whole group) right behind.
    Backward,
    /// Behind everything.
    Back,
}

impl ReorderTo {
    /// Its name in `object.reorder`.
    pub fn key(self) -> &'static str {
        match self {
            ReorderTo::Front => "front",
            ReorderTo::Forward => "forward",
            ReorderTo::Backward => "backward",
            ReorderTo::Back => "back",
        }
    }

    /// Why moving this way changes nothing for a selection: it is already
    /// in front (or at the back).
    pub fn refusal(self) -> &'static str {
        match self {
            ReorderTo::Front | ReorderTo::Forward => {
                "Already in front: nothing lies in front of the selection (in its group, when it is in one)."
            }
            ReorderTo::Backward | ReorderTo::Back => {
                "Already at the back: nothing lies behind the selection (in its group, when it is in one)."
            }
        }
    }
}

/// The document order `order` after moving the objects `leaves` to `to`.
/// What moves as one is a unit of `tree` (a whole group, or an object
/// picked on its own): its objects end up next to each other, in their
/// order. A step forward or back passes one sibling at the unit's own
/// level: inside a group, the next member (or member group), and nothing
/// at the end of the group; at the top level, the next object or whole
/// group. Equal to `order`
/// when nothing can move that way.
pub fn reordered(
    order: &[ObjectId],
    tree: &flatcraft_core::nodes::Tree,
    leaves: &[ObjectId],
    to: ReorderTo,
) -> Vec<ObjectId> {
    let chosen: std::collections::BTreeSet<ObjectId> = leaves.iter().copied().collect();
    let (picked, rest): (Vec<ObjectId>, Vec<ObjectId>) =
        order.iter().partition(|id| chosen.contains(id));
    match to {
        ReorderTo::Front => return rest.into_iter().chain(picked).collect(),
        ReorderTo::Back => return picked.into_iter().chain(rest).collect(),
        ReorderTo::Forward | ReorderTo::Backward => {}
    }
    let forward = to == ReorderTo::Forward;
    let mut order = order.to_vec();
    let at = |order: &[ObjectId], id: ObjectId| order.iter().position(|x| *x == id);
    // (the unit, its objects that move)
    let mut blocks: Vec<(ObjectId, Vec<ObjectId>)> = tree
        .units(leaves)
        .into_iter()
        .map(|u| {
            let objects = tree
                .leaves_of(u)
                .into_iter()
                .filter(|l| chosen.contains(l))
                .collect::<Vec<_>>();
            (u, objects)
        })
        .filter(|(_, b)| !b.is_empty())
        .collect();
    // The block nearest the way it moves goes first, so blocks keep
    // their order among themselves.
    let edge = |order: &[ObjectId], b: &[ObjectId]| {
        let p = b.iter().filter_map(|id| at(order, *id));
        if forward { p.max() } else { p.min() }
    };
    blocks.sort_by_key(|(_, b)| edge(&order, b));
    if forward {
        blocks.reverse();
    }
    for (unit, block) in blocks {
        let Some(end) = edge(&order, &block) else {
            continue;
        };
        // Inside a group the unit steps among its siblings only: at the
        // end of its group it stays.
        let scope = tree.parent(unit);
        let sibling =
            |o: &&ObjectId| !chosen.contains(*o) && scope.is_none_or(|g| tree.within(**o, g));
        let next = if forward {
            order[end + 1..].iter().find(sibling)
        } else {
            order[..end].iter().rev().find(sibling)
        };
        let Some(&next) = next else {
            continue;
        };
        // What is passed is the sibling at the moving unit's own level
        // that holds `next`: the child of their nearest common group (a
        // sibling object, or a sibling group as a whole), without what
        // moves.
        let around: std::collections::BTreeSet<ObjectId> =
            tree.ancestors(unit).into_iter().collect();
        let mut passed = next;
        for g in tree.ancestors(next) {
            if around.contains(&g) {
                break;
            }
            passed = g;
        }
        let other: Vec<ObjectId> = tree
            .leaves_of(passed)
            .into_iter()
            .filter(|l| !chosen.contains(l))
            .collect();
        let mut block_sorted = block.clone();
        block_sorted.sort_by_key(|id| at(&order, *id));
        order.retain(|id| !block.contains(id));
        let positions = other.iter().filter_map(|id| at(&order, *id));
        let insert = if forward {
            positions.max().map_or(order.len(), |p| p + 1)
        } else {
            positions.min().unwrap_or(0)
        };
        for (k, id) in block_sorted.into_iter().enumerate() {
            order.insert(insert + k, id);
        }
    }
    order
}

/// The document order `order` with the objects `leaves` put right next to
/// `target` (an object or a group): right behind it, or right in front of
/// it with `in_front`. What moves must be the target's siblings (in the
/// same group, or all at the top level), so every group stays in one
/// piece; the moved objects keep their order among themselves.
pub fn placed_next_to(
    order: &[ObjectId],
    tree: &flatcraft_core::nodes::Tree,
    leaves: &[ObjectId],
    target: ObjectId,
    in_front: bool,
) -> Result<Vec<ObjectId>, String> {
    let at_target = tree.leaves_of(target);
    if at_target.is_empty() {
        return Err(format!("there is no object or group {}", target.0));
    }
    let chosen: std::collections::BTreeSet<ObjectId> = leaves.iter().copied().collect();
    if at_target.iter().any(|l| chosen.contains(l)) {
        return Err("an object cannot be placed next to itself".into());
    }
    let scope = tree.parent(target);
    if tree.units(leaves).iter().any(|u| tree.parent(*u) != scope) {
        return Err("behind and in_front_of take a sibling: an object or group in the same group as what moves (or both at the top level). Move it into that group first with object.move_to_group".into());
    }
    let (picked, mut rest): (Vec<ObjectId>, Vec<ObjectId>) =
        order.iter().partition(|id| chosen.contains(id));
    let spots = rest
        .iter()
        .enumerate()
        .filter(|(_, id)| at_target.contains(id))
        .map(|(k, _)| k);
    let insert = if in_front {
        spots.max().map(|k| k + 1)
    } else {
        spots.min()
    }
    .unwrap_or(rest.len());
    rest.splice(insert..insert, picked);
    Ok(rest)
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReorderParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// front, forward (one step), backward (one step) or back. Leave it
    /// out when giving behind or in_front_of.
    #[serde(default)]
    pub to: Option<ReorderTo>,
    /// Put them right behind this object or group (a sibling).
    #[serde(default)]
    pub behind: Option<u64>,
    /// Put them right in front of this object or group (a sibling).
    #[serde(default)]
    pub in_front_of: Option<u64>,
}

fn run_reorder(s: &mut Session, p: ReorderParams, _: Origin) -> Result<Value, CommandError> {
    let leaves = super::resolve_ids(s, &p.ids)?;
    let doc = &s.doc().document;
    let order: Vec<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
    let tree = doc.tree();
    let new = match (p.to, p.behind, p.in_front_of) {
        (Some(to), None, None) => reordered(&order, &tree, &leaves, to),
        (None, Some(t), None) => placed_next_to(&order, &tree, &leaves, ObjectId(t), false)
            .map_err(CommandError::InvalidParams)?,
        (None, None, Some(t)) => placed_next_to(&order, &tree, &leaves, ObjectId(t), true)
            .map_err(CommandError::InvalidParams)?,
        _ => {
            return Err(CommandError::InvalidParams(
                "give exactly one of to, behind or in_front_of".into(),
            ));
        }
    };
    let changed = new != order;
    if changed {
        let doc = &mut s.doc_mut().document;
        let place: std::collections::BTreeMap<ObjectId, usize> =
            new.iter().enumerate().map(|(k, id)| (*id, k)).collect();
        doc.objects
            .sort_by_key(|o| place.get(&o.id).copied().unwrap_or(usize::MAX));
    }
    Ok(json!({ "ids": ids_json(&leaves), "order": ids_json(&new), "changed": changed }))
}

command!(
    ObjectReorder,
    id: "object.reorder",
    title: "Arrange order",
    mutates: true,
    params: ReorderParams,
    run: run_reorder,
    description: "Changes which objects lie in front, in one undo step (the window's Bring to front Shift+Cmd+], Bring forward Cmd+], Send backward Cmd+[ and Send to back Shift+Cmd+[, Ctrl on Windows and Linux). The stacking order is the document order (document.state lists objects in it): later objects lie in front. It decides what the visible_outline line mode covers, and how the canvas draws overlaps. to: front puts them in front of everything, back behind everything, forward one step in front of the next sibling, backward one step behind the sibling right behind; a sibling is an object or a whole group at the same level, so a group is passed as one block. A whole group moves as one block; its objects end up next to each other. Objects picked inside a group move on their own and step only among the members of their group (at the end of the group they stay). Nothing moves on the mat. Instead of to, behind or in_front_of puts them right behind or right in front of one sibling (an object or group id in the same group, or both at the top level), as the Objects panel does when a row is dragged above or below another row; give exactly one of to, behind and in_front_of. Already in front (or at the back, or already next to it) changes nothing and records no undo step. An empty ids list means the current selection. Returns {ids (the objects moved), order (every object id in the new order, back to front), changed}.",
);
