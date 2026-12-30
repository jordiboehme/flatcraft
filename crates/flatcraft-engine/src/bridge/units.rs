//! Bridges in Auto-arrange and Auto-copy groups. A bridge is never a unit
//! of its own: it goes with the unit of its first host. A host that is a
//! unit on its own is wrapped with its bridges in a plain group.

use std::collections::BTreeSet;

use flatcraft_core::document::{Document, ObjectId};

/// Why a bridge never goes into an Auto group without its host.
pub const ALONE: &str = "A bridge only goes into an Auto group with the shape it holds.";

/// The first host of `id` that is still in `doc`, when `id` is a bridge.
fn first_host(doc: &Document, id: ObjectId) -> Option<ObjectId> {
    let b = doc.get(id)?.bridge.as_ref()?;
    b.hosts.iter().copied().find(|h| doc.get(*h).is_some())
}

/// Moves the objects `ids` in the document order to right after the
/// objects of `after`, in their order: in front of them.
fn put_after(doc: &mut Document, after: &[ObjectId], ids: &[ObjectId]) {
    let moving: Vec<_> = ids.iter().filter_map(|id| doc.remove(*id)).collect();
    let at = doc
        .objects
        .iter()
        .rposition(|o| after.contains(&o.id))
        .map_or(doc.objects.len(), |k| k + 1);
    doc.objects.splice(at..at, moving);
}

/// Wraps the object `host` and the `bridges` in a new plain group at the
/// host's place: in its parent, at its place in the member order, with
/// the bridges right in front of it. The group takes the host's part in
/// its parent's Auto group: the Auto-copy source, its turn, the
/// overflow. Returns the group's id.
pub fn wrap(doc: &mut Document, host: ObjectId, bridges: &[ObjectId]) -> ObjectId {
    let parent = doc.get(host).and_then(|o| o.parent);
    put_after(doc, &[host], bridges);
    for b in bridges {
        doc.set_parent(*b, parent);
    }
    let auto = parent
        .and_then(|g| doc.group_node(g))
        .and_then(|n| n.auto_arrange.clone());
    let mut ids = vec![host];
    ids.extend(bridges);
    let name = doc.new_group_name();
    let w = doc.group(&ids, name);
    if let (Some(g), Some(was)) = (parent, auto)
        && let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut())
    {
        if let Some(c) = a.copies.as_mut()
            && was.copies.is_some_and(|c| c.source == host)
        {
            c.source = w;
        }
        let deg = was.turn_of(host);
        if deg != 0.0 {
            a.set_turn(host, 0.0);
            a.set_turn(w, deg);
        }
        if was.overflow.contains(&host) {
            a.overflow.retain(|t| *t != host);
            a.overflow.push(w);
        }
    }
    w
}

/// Brings the bridges of the units `ids` (objects or groups, about to go
/// into an Auto group, or to become one) along with them. Every bridge
/// whose first host lies in a unit comes, named in `ids` or not: a unit
/// that is that host itself is wrapped with its bridges in a plain group
/// ([`wrap`]), else the bridge joins its host's own group. Returns the
/// units with the wrapped hosts replaced by their groups and the bridges
/// left out. Refused with [`ALONE`] for a bridge in `ids` whose first
/// host lies in none of them.
pub fn fold(doc: &mut Document, ids: &[ObjectId]) -> Result<Vec<ObjectId>, String> {
    if !doc.objects.iter().any(|o| o.bridge.is_some()) {
        return Ok(ids.to_vec());
    }
    let tree = doc.tree();
    let is_bridge = |id: ObjectId| doc.get(id).is_some_and(|o| o.bridge.is_some());
    let units: Vec<ObjectId> = ids.iter().copied().filter(|id| !is_bridge(*id)).collect();
    let named: BTreeSet<ObjectId> = ids.iter().copied().filter(|id| is_bridge(*id)).collect();
    // Each bridge that comes, with its first host and the unit it lies in.
    let mut coming: Vec<(ObjectId, ObjectId, ObjectId)> = Vec::new();
    for o in doc.objects.iter().filter(|o| o.bridge.is_some()) {
        let Some(h) = first_host(doc, o.id) else {
            continue;
        };
        let Some(u) = units.iter().copied().find(|u| tree.within(h, *u)) else {
            continue;
        };
        if !tree.within(o.id, u) {
            coming.push((o.id, h, u));
        }
    }
    if named.iter().any(|b| {
        !coming.iter().any(|(c, _, _)| c == b) && !units.iter().any(|u| tree.within(*b, *u))
    }) {
        return Err(ALONE.into());
    }
    let mut out = units;
    for u in out.iter_mut() {
        let mine: Vec<(ObjectId, ObjectId)> = coming
            .iter()
            .filter(|(_, _, unit)| unit == u)
            .map(|(b, h, _)| (*b, *h))
            .collect();
        if mine.is_empty() {
            continue;
        }
        if tree.is_leaf(*u) {
            let bridges: Vec<ObjectId> = mine.iter().map(|(b, _)| *b).collect();
            *u = wrap(doc, *u, &bridges);
            continue;
        }
        // The host lies in the group `u`: each bridge joins its host's
        // own group, in front of it.
        for (b, h) in mine {
            let parent = doc.get(h).and_then(|o| o.parent);
            let along = parent.map_or_else(Vec::new, |p| doc.tree().leaves_of(p));
            put_after(doc, &along, &[b]);
            doc.set_parent(b, parent);
        }
        doc.normalize_groups();
    }
    // A group that lost its bridges may have dissolved.
    doc.normalize_groups();
    out.retain(|u| doc.has_node(*u));
    Ok(out)
}
