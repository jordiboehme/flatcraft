//! The object clipboard: one per session, shared by every open document,
//! never saved and not part of undo. `object.copy` and `object.cut` fill
//! it, `object.paste` inserts it (see `commands::clipboard`).

use std::collections::{BTreeMap, BTreeSet};

use flatcraft_core::auto_arrange::{AutoArrange, AutoCopies};
use flatcraft_core::document::{Document, GroupId, Object, ObjectId};
use flatcraft_core::nodes::GroupNode;
use kurbo::{Rect, Vec2};

use crate::commands::object::FreeMat;
use crate::commands::{common_box, placed_bounds_or_center, translate};
use crate::cutgeom::Knife;
use crate::offset::links::relink_outline;

/// The refusal of `object.paste` with an empty clipboard. The window shows
/// the same text.
pub const NOTHING_TO_PASTE: &str = "Nothing to paste yet. Copy or cut objects first.";

/// The most steps a paste goes aside to find a spot no object has yet.
const MAX_STEPS: u32 = 500;

/// A frozen copy of the copied units (objects and whole groups), with
/// their original ids, the document they came from and their box.
#[derive(Debug, Clone)]
pub struct Clipboard {
    /// Only the copied objects and the group nodes inside the copied
    /// units, in document order. Each unit's own `parent` is `None`.
    pub(crate) content: Document,
    /// The copied units (objects and groups) in document order.
    pub(crate) units: Vec<ObjectId>,
    /// The id of the document they were copied or cut from (it may be
    /// closed by now).
    pub from_doc_id: u64,
    /// The box of the units together, as `commands::common_box` measures
    /// it (an Auto-arrange group by its frame). `Rect::ZERO` when nothing
    /// could be measured.
    pub bounds: Rect,
    /// The units an Auto-arrange group of the source document had turned
    /// by 90 degrees, with that group: pasted back into it, they stay
    /// turned by it, as `object.duplicate` keeps them.
    pub(crate) turned: Vec<(ObjectId, ObjectId)>,
}

/// What the window and `document.state` show of the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipboardInfo {
    /// How many objects it holds.
    pub count: usize,
    /// The document they were copied or cut from.
    pub from_doc_id: u64,
    /// It holds an Auto-arrange group (also one inside a copied group),
    /// which no Auto-arrange group takes in.
    pub holds_auto: bool,
    /// It holds an Auto-copy group (also one inside a copied group).
    pub holds_copy: bool,
}

impl Clipboard {
    /// Copies the units `units` of `doc` (document `doc_id`): every object
    /// of every unit and every group node that lies in one.
    pub(crate) fn take(doc: &Document, doc_id: u64, units: &[ObjectId], knife: Knife) -> Clipboard {
        let tree = doc.tree();
        let leaves: std::collections::BTreeSet<ObjectId> =
            units.iter().flat_map(|u| tree.leaves_of(*u)).collect();
        let mut content = Document::new(doc.job.clone());
        content.objects = doc
            .objects
            .iter()
            .filter(|o| leaves.contains(&o.id))
            .cloned()
            .collect();
        content.groups = doc
            .groups
            .iter()
            .filter(|g| units.iter().any(|u| tree.within(g.id, *u)))
            .cloned()
            .collect();
        for unit in units {
            if let Some(o) = content.objects.iter_mut().find(|o| o.id == *unit) {
                o.parent = None;
            }
            if let Some(g) = content.group_node_mut(*unit) {
                g.parent = None;
            }
        }
        // Units in document order: by where their first object is.
        let at = |u: &ObjectId| {
            let first = tree.leaves_of(*u).first().copied().unwrap_or(*u);
            doc.objects
                .iter()
                .position(|o| o.id == first)
                .unwrap_or(usize::MAX)
        };
        let mut ordered = units.to_vec();
        ordered.sort_by_key(at);
        let turned = ordered
            .iter()
            .filter_map(|u| {
                let g = tree.parent(*u)?;
                let a = doc.group_node(g)?.auto_arrange.as_ref()?;
                a.turned.contains(u).then_some((*u, g))
            })
            .collect();
        Clipboard {
            content,
            units: ordered,
            from_doc_id: doc_id,
            bounds: common_box(doc, units, knife).unwrap_or(Rect::ZERO),
            turned,
        }
    }

    /// How many objects the clipboard holds.
    pub fn count(&self) -> usize {
        self.content.objects.len()
    }

    /// True when it holds an Auto-arrange group, also one inside a
    /// copied group.
    pub fn holds_auto(&self) -> bool {
        let tree = self.content.tree();
        self.units.iter().any(|u| tree.holds_auto(*u))
    }

    /// True when it holds an Auto-copy group, also one inside a copied
    /// group.
    pub fn holds_copy(&self) -> bool {
        let tree = self.content.tree();
        self.units
            .iter()
            .any(|u| crate::auto_group::holds_copy(&tree, *u))
    }

    /// The [`ClipboardInfo`] of this clipboard.
    pub fn info(&self) -> ClipboardInfo {
        ClipboardInfo {
            count: self.count(),
            from_doc_id: self.from_doc_id,
            holds_auto: self.holds_auto(),
            holds_copy: self.holds_copy(),
        }
    }
}

/// What [`insert`] added.
#[derive(Debug)]
pub(crate) struct Inserted {
    /// The new units, in the clipboard's order.
    pub units: Vec<ObjectId>,
    /// The new objects, in the clipboard's order.
    pub leaves: Vec<ObjectId>,
}

/// Inserts the content of `clip` into `dst` with new ids, every object
/// moved by `shift`, the new objects in front of the others. The units go
/// into group `parent` (`None`: the top level); groups inside them come
/// along as new groups. A copied Auto-arrange group keeps its settings:
/// its frame moves by `shift`, and its `turned` and `overflow` lists name
/// the new objects. A new object was never cut on its own. A unit the
/// Auto-arrange group `parent` had turned before it was copied stays
/// turned by it (with `same_doc`).
///
/// Links: the members of one set of linked copies in the clipboard stay
/// one set. With `same_doc` (`clip` was taken from `dst`), they join the
/// set they were copied from while one of its members still has equal
/// shared values, and take that member's shared data; otherwise they
/// form a new set with an id no object of `dst` uses (a set of one
/// dissolves at the end of the command). A set with an object in a copied
/// Auto-copy group always forms a new set, also with `same_doc`, and the
/// group's source names its new copy. An outline whose sources are all
/// in the clipboard follows the new ones ([`relink_outline`]): it is not
/// moved here, the follow pass carries it with them. Any other outline is
/// a plain shape that keeps its current outline.
///
/// [`relink_outline`]: crate::offset::links::relink_outline
pub(crate) fn insert(
    dst: &mut Document,
    clip: &Clipboard,
    shift: Vec2,
    parent: Option<ObjectId>,
    same_doc: bool,
) -> Inserted {
    let content = &clip.content;
    let mut map = BTreeMap::new();
    for id in content
        .groups
        .iter()
        .map(|g| g.id)
        .chain(content.objects.iter().map(|o| o.id))
    {
        map.insert(id, dst.take_id());
    }
    // One decision per set of linked copies in the clipboard, before
    // anything is added: the set it joins (with the member to take the
    // shared data from), or a new set.
    let mut fresh = dst.new_group_id().0;
    // A set with an object in a copied Auto-copy group is always new: the
    // pasted group never shares its looks with the group it came from.
    let own: BTreeSet<GroupId> = if content
        .groups
        .iter()
        .any(|g| g.auto_arrange.as_ref().is_some_and(|a| a.copies.is_some()))
    {
        let tree = content.tree();
        content
            .objects
            .iter()
            .filter(|o| tree.auto_copy_of(o.id).is_some())
            .filter_map(|o| o.link_group)
            .collect()
    } else {
        BTreeSet::new()
    };
    let mut sets: BTreeMap<GroupId, (GroupId, Option<Object>)> = BTreeMap::new();
    for o in &content.objects {
        let Some(g) = o.link_group.filter(|g| !sets.contains_key(g)) else {
            continue;
        };
        let member = (same_doc && !own.contains(&g))
            .then(|| {
                dst.group_members(g)
                    .into_iter()
                    .filter_map(|m| dst.get(m))
                    .find(|m| m.shared_values_eq(o))
                    .cloned()
            })
            .flatten();
        let to = if member.is_some() {
            g
        } else {
            fresh += 1;
            GroupId(fresh - 1)
        };
        sets.insert(g, (to, member));
    }
    // A unit's own parent is `None` in the clipboard; every other node's
    // parent is a group in the clipboard.
    let parent_of = |p: Option<ObjectId>| match p {
        None => parent,
        Some(p) => map.get(&p).copied(),
    };
    let remap = |ids: &[ObjectId]| -> Vec<ObjectId> {
        ids.iter().filter_map(|c| map.get(c).copied()).collect()
    };
    for g in &content.groups {
        dst.groups.push(GroupNode {
            id: map[&g.id],
            name: g.name.clone(),
            parent: parent_of(g.parent),
            rotation_deg: g.rotation_deg,
            auto_arrange: g.auto_arrange.as_ref().map(|a| AutoArrange {
                frame: a.frame + shift,
                turned: remap(&a.turned),
                overflow: remap(&a.overflow),
                copies: a.copies.map(|c| AutoCopies {
                    source: map.get(&c.source).copied().unwrap_or(c.source),
                    ..c
                }),
                ..a.clone()
            }),
            projection: None,
        });
    }
    let copy_of = |id: ObjectId| map.get(&id).copied();
    let mut leaves = Vec::new();
    for c in &content.objects {
        let mut o = c.clone();
        o.id = map[&o.id];
        o.parent = parent_of(o.parent);
        o.cut_alone = false;
        // A pasted projection is a plain object, wherever it lands.
        o.projection = None;
        if let Some((to, member)) = o.link_group.and_then(|g| sets.get(&g)) {
            o.link_group = Some(*to);
            if let Some(m) = member {
                o.take_shared(m);
            }
        }
        let follows = o.offset.is_some() && relink_outline(&mut o, c.transform, &copy_of);
        if !follows {
            if o.offset.take().is_some() {
                crate::offset::object::rebase(&mut o);
            }
            translate(&mut o, shift);
        }
        leaves.push(o.id);
        dst.objects.push(o);
    }
    // Copied bridges hold the copies of their hosts.
    let pairs: Vec<(ObjectId, ObjectId)> = content
        .objects
        .iter()
        .filter_map(|o| Some((o.id, copy_of(o.id)?)))
        .collect();
    crate::bridge::follow::remap_copies(dst, &pairs);
    // Pasted back into the Auto-arrange group that turned them, they stay
    // turned by it: their own angle stays the original's.
    if same_doc
        && let Some(g) = parent
        && let Some(a) = dst.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut())
    {
        for (u, from) in &clip.turned {
            if *from == g
                && let Some(new) = map.get(u)
            {
                a.turned.push(*new);
            }
        }
    }
    Inserted {
        units: clip
            .units
            .iter()
            .filter_map(|u| map.get(u).copied())
            .collect(),
        leaves,
    }
}

/// Where a paste with no place given goes: the smallest k from 0 to 500
/// for which no object of `dst` has the box of a clipboard object moved by
/// k times `step` (all four edges within 1e-6 mm), and no Auto-arrange
/// frame of the clipboard moved by k times `step` overlaps an
/// Auto-arrange frame of `dst` (the two groups would push each other's
/// objects out of their frames). Returns k times `step` and k. A linked
/// outline whose sources are all in the clipboard does not count (it
/// follows them). When k > 0 and the clipboard holds an Auto-arrange
/// group, the whole block moves so that the first such group's frame
/// lands on the free spot of `area` nearest to the frame moved by k times
/// `step`, as `object.duplicate` places a copy of one. Without a free
/// spot, the frame goes right of the original one, at the same height,
/// and further right, a frame width and the spacing at a time, while it
/// overlaps an Auto-arrange frame of `dst`, so a second paste never lands
/// on the first.
pub(crate) fn paste_shift(
    dst: &Document,
    clip: &Clipboard,
    step: Vec2,
    knife: Knife,
    area: Option<Rect>,
) -> (Vec2, u32) {
    let taken: Vec<Rect> = dst
        .objects
        .iter()
        .map(|o| placed_bounds_or_center(o, knife))
        .collect();
    let content = &clip.content;
    let in_clip: BTreeSet<ObjectId> = content.objects.iter().map(|o| o.id).collect();
    let boxes: Vec<Rect> = content
        .objects
        .iter()
        .filter(|o| {
            !o.offset
                .as_ref()
                .is_some_and(|f| f.source_ids().iter().all(|s| in_clip.contains(s)))
        })
        .map(|o| placed_bounds_or_center(o, knife))
        .collect();
    let same = |a: Rect, b: Rect| {
        (a.x0 - b.x0).abs() <= 1e-6
            && (a.y0 - b.y0).abs() <= 1e-6
            && (a.x1 - b.x1).abs() <= 1e-6
            && (a.y1 - b.y1).abs() <= 1e-6
    };
    // Frames that share more than an edge.
    let meets = |a: Rect, b: Rect| a.intersect(b).area() > 0.0;
    let frames: Vec<Rect> = dst
        .groups
        .iter()
        .filter_map(|g| g.auto_arrange.as_ref().map(|a| a.frame))
        .collect();
    let clip_frames: Vec<Rect> = content
        .groups
        .iter()
        .filter_map(|g| g.auto_arrange.as_ref().map(|a| a.frame))
        .collect();
    let k = (0..=MAX_STEPS)
        .find(|k| {
            let by = step * f64::from(*k);
            boxes
                .iter()
                .all(|b| !taken.iter().any(|t| same(*b + by, *t)))
                && clip_frames
                    .iter()
                    .all(|c| !frames.iter().any(|f| meets(*c + by, *f)))
        })
        .unwrap_or(MAX_STEPS);
    let by = step * f64::from(k);
    if k == 0 {
        return (by, k);
    }
    let auto = content.groups.iter().find_map(|g| g.auto_arrange.as_ref());
    match auto {
        Some(a) => {
            let mut free = FreeMat::new(dst, area, knife);
            let mut shift = free.shift_for_frame(a.frame, a.spacing_mm, by);
            // A free spot is clear of every frame, so this only steps
            // along the row right of the original.
            while frames.iter().any(|f| meets(a.frame + shift, *f)) {
                shift.x += a.frame.width() + a.spacing_mm;
            }
            (shift, k)
        }
        None => (by, k),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::session::{Origin, Session};

    fn session(dir: &std::path::Path) -> Session {
        let profiles = flatcraft_device::ProfileStore::load(dir).unwrap();
        crate::machines::Machines::seeded(Some(dir.join("output")))
            .save(dir)
            .unwrap();
        Session::new(
            profiles,
            crate::prefs::Preferences::default(),
            false,
            dir.to_path_buf(),
        )
    }

    fn rect(s: &mut Session, x: f64) -> u64 {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#;
        let id = s
            .execute(
                "object.import_svg",
                json!({ "svg": svg, "name": "r" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        s.execute(
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": 10.0 }),
            Origin::User,
        )
        .unwrap();
        id
    }

    fn group(s: &mut Session, ids: &[u64]) -> u64 {
        s.execute("object.group", json!({ "ids": ids }), Origin::User)
            .unwrap()["group_id"]
            .as_u64()
            .unwrap()
    }

    #[test]
    fn a_copied_inner_group_keeps_its_nodes_and_loses_its_own_parent() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let a = rect(&mut s, 10.0);
        let b = rect(&mut s, 30.0);
        let c = rect(&mut s, 50.0);
        let d = rect(&mut s, 70.0);
        let inner = group(&mut s, &[a, b]);
        let outer = group(&mut s, &[inner, c]);
        // `d` and `inner` given out of document order.
        s.execute("object.copy", json!({ "ids": [d, inner] }), Origin::User)
            .unwrap();
        let clip = s.clipboard.as_ref().unwrap();
        let ids = |v: Vec<u64>| v.into_iter().map(ObjectId).collect::<Vec<_>>();
        assert_eq!(clip.units, ids(vec![inner, d]));
        assert_eq!(
            clip.content
                .objects
                .iter()
                .map(|o| o.id)
                .collect::<Vec<_>>(),
            ids(vec![a, b, d])
        );
        assert_eq!(
            clip.content.groups.iter().map(|g| g.id).collect::<Vec<_>>(),
            ids(vec![inner])
        );
        assert_eq!(clip.content.groups[0].parent, None);
        assert_eq!(clip.content.objects[0].parent, Some(ObjectId(inner)));
        assert_eq!(clip.count(), 3);
        assert!(s.doc().document.group_node(ObjectId(outer)).is_some());
        assert_eq!(clip.from_doc_id, s.doc().id());
    }

    #[test]
    fn a_lone_member_is_copied_without_its_group() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(dir.path());
        let a = rect(&mut s, 10.0);
        let b = rect(&mut s, 30.0);
        group(&mut s, &[a, b]);
        s.execute("object.copy", json!({ "ids": [b] }), Origin::User)
            .unwrap();
        let clip = s.clipboard.as_ref().unwrap();
        assert!(clip.content.groups.is_empty());
        assert_eq!(clip.content.objects.len(), 1);
        assert_eq!(clip.content.objects[0].parent, None);
        assert_eq!(clip.units, vec![ObjectId(b)]);
    }
}
