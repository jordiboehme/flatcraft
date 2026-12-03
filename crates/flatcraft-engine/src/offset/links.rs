//! Who follows whom: the linked outlines of a document and their sources.

use flatcraft_core::document::{Document, Object, ObjectId};

/// True when `id` is a linked outline.
pub fn linked(doc: &Document, id: ObjectId) -> bool {
    doc.get(id).is_some_and(|o| o.offset.is_some())
}

/// The listed sources of `outline` that exist and are not outlines
/// themselves, in listed order.
pub fn sources_of<'a>(doc: &'a Document, outline: &Object) -> Vec<&'a Object> {
    let Some(offset) = outline.offset.as_ref() else {
        return Vec::new();
    };
    offset
        .sources
        .iter()
        .filter_map(|s| doc.get(s.object))
        .filter(|o| o.offset.is_none())
        .collect()
}

/// The linked outlines that list `id` as a source, in document order.
pub fn outlines_of(doc: &Document, id: ObjectId) -> Vec<ObjectId> {
    doc.objects
        .iter()
        .filter(|o| {
            o.offset
                .as_ref()
                .is_some_and(|f| f.sources.iter().any(|s| s.object == id))
        })
        .map(|o| o.id)
        .collect()
}

/// `ids` with every linked outline replaced by its sources, each once, in
/// order. What moves, turns, flips or scales when a command is given an
/// outline: the outline itself is only ever carried by the follow pass.
/// An outline with no source left stays itself.
pub fn redirect(doc: &Document, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut out: Vec<ObjectId> = Vec::with_capacity(ids.len());
    for id in ids {
        let sources: Vec<ObjectId> = doc
            .get(*id)
            .map(|o| sources_of(doc, o).iter().map(|s| s.id).collect())
            .unwrap_or_default();
        let got = if sources.is_empty() {
            vec![*id]
        } else {
            sources
        };
        for g in got {
            if !out.contains(&g) {
                out.push(g);
            }
        }
    }
    out
}

/// The units of `units` joined by outline links, as lists of units in the
/// given order: a unit that holds a linked outline joins every unit that
/// holds one of its sources, and units holding outlines with a shared
/// source join too. Joined units are measured as one box and move as one.
pub(crate) fn joined(doc: &Document, units: &[ObjectId]) -> Vec<Vec<ObjectId>> {
    let leaves: Vec<Vec<ObjectId>> = units
        .iter()
        .map(|u| crate::commands::unit_leaves(doc, *u))
        .collect();
    let unit_of = |id: ObjectId| leaves.iter().position(|l| l.contains(&id));
    let mut root: Vec<usize> = (0..units.len()).collect();
    fn find(root: &mut [usize], mut i: usize) -> usize {
        while root[i] != i {
            root[i] = root[root[i]];
            i = root[i];
        }
        i
    }
    // The first unit seen holding an outline of each source.
    let mut outline_unit: Vec<(ObjectId, usize)> = Vec::new();
    for (i, unit_leaves) in leaves.iter().enumerate() {
        for leaf in unit_leaves {
            let Some(o) = doc.get(*leaf).filter(|o| o.offset.is_some()) else {
                continue;
            };
            for src in sources_of(doc, o) {
                let mut join = |j: usize| {
                    let (a, b) = (find(&mut root, i), find(&mut root, j));
                    root[a.max(b)] = a.min(b);
                };
                if let Some(j) = unit_of(src.id) {
                    join(j);
                }
                match outline_unit.iter().find(|(s, _)| *s == src.id) {
                    Some(&(_, j)) => join(j),
                    None => outline_unit.push((src.id, i)),
                }
            }
        }
    }
    let mut out: Vec<(usize, Vec<ObjectId>)> = Vec::new();
    for (i, unit) in units.iter().enumerate() {
        let r = find(&mut root, i);
        match out.iter_mut().find(|(k, _)| *k == r) {
            Some((_, list)) => list.push(*unit),
            None => out.push((r, vec![*unit])),
        }
    }
    out.into_iter().map(|(_, list)| list).collect()
}

/// The objects of each of `units`, where units joined by an outline link
/// (a linked outline in one, one of its sources in another, or outlines
/// with a shared source) are one entry: measured as one box, moved as one
/// (through [`redirect`]). In the order of the first unit of each entry.
pub fn joined_units(doc: &Document, units: &[ObjectId]) -> Vec<Vec<ObjectId>> {
    joined(doc, units)
        .into_iter()
        .map(|list| {
            list.iter()
                .flat_map(|u| crate::commands::unit_leaves(doc, *u))
                .collect()
        })
        .collect()
}

/// Each linked outline of `doc` with its sources ([`sources_of`]), in
/// document order: the input of [`crate::placement::join_outlines`].
pub fn outline_sources(doc: &Document) -> Vec<(ObjectId, Vec<ObjectId>)> {
    doc.objects
        .iter()
        .filter(|o| o.offset.is_some())
        .map(|o| (o.id, sources_of(doc, o).iter().map(|s| s.id).collect()))
        .collect()
}

/// Every link of a document at once: for each source, the linked outlines
/// that list it, in document order.
#[derive(Debug, Default)]
pub struct Links {
    pub by_source: std::collections::BTreeMap<ObjectId, Vec<ObjectId>>,
}

/// The links of `doc`, read in one pass.
pub fn links(doc: &Document) -> Links {
    let mut out = Links::default();
    for o in &doc.objects {
        let Some(offset) = o.offset.as_ref() else {
            continue;
        };
        for s in &offset.sources {
            out.by_source.entry(s.object).or_default().push(o.id);
        }
    }
    out
}

/// True when a linked outline lists `id` and leaves it uncut (its
/// `cut_original` off).
fn greyed(doc: &Document, id: ObjectId) -> bool {
    doc.objects.iter().any(|o| {
        o.offset
            .as_ref()
            .is_some_and(|f| !f.cut_original && f.sources.iter().any(|s| s.object == id))
    })
}

/// Makes the linked outline `id` a plain shape: it stops following, and its
/// shape, place, name and cache bytes stay (its local mm are [`rebase`]d,
/// so it matches its cache SVG). So that what is cut stays the same, every
/// source it left uncut gets its Cut switch off, unless another linked
/// outline still leaves that source uncut. Returns the sources whose
/// switch it turned off, in listed order. Not a linked outline: nothing
/// changes.
///
/// [`rebase`]: super::object::rebase
pub fn detach(doc: &mut Document, id: ObjectId) -> Vec<ObjectId> {
    let Some(o) = doc.get_mut(id) else {
        return Vec::new();
    };
    let Some(offset) = o.offset.take() else {
        return Vec::new();
    };
    super::object::rebase(o);
    if offset.cut_original {
        return Vec::new();
    }
    let mut skipped = Vec::new();
    for s in &offset.sources {
        // The outline is plain already, so only another one counts.
        if greyed(doc, s.object) {
            continue;
        }
        if let Some(src) = doc.get_mut(s.object)
            && src.cut_enabled
        {
            src.cut_enabled = false;
            skipped.push(s.object);
        }
    }
    skipped
}
