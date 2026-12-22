//! Who follows whom: the linked outlines of a document and their sources.

use std::collections::BTreeMap;

use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::transform::Transform;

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

/// The sources an outline is built from ([`sources_of`]) without the ones
/// that do not fit their Auto-arrange group (`overflow`, as
/// [`Document::overflow_leaves`] gives it): those are not cut, so the
/// outline must not wrap the place where they wait. When every source
/// overflows, all of them: the outline then is not cut either
/// ([`left_out`]) and keeps following them.
pub fn built_from<'a>(
    doc: &'a Document,
    outline: &Object,
    overflow: &BTreeMap<ObjectId, ObjectId>,
) -> Vec<&'a Object> {
    let all = sources_of(doc, outline);
    if overflow.is_empty() {
        return all;
    }
    let fit: Vec<&Object> = all
        .iter()
        .copied()
        .filter(|o| !overflow.contains_key(&o.id))
        .collect();
    if fit.is_empty() { all } else { fit }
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

/// `ids` with every projection replaced by its original
/// ([`crate::projection::redirect_one`]), then every linked outline by its
/// sources, each once, in order. What moves, turns, flips or scales when
/// a command is given a projection or an outline: both are only ever
/// placed by their follow passes. An outline with no source left stays
/// itself.
pub fn redirect(doc: &Document, ids: &[ObjectId]) -> Vec<ObjectId> {
    let mut out: Vec<ObjectId> = Vec::with_capacity(ids.len());
    for id in ids {
        let id = &crate::projection::redirect_one(doc, *id);
        let sources: Vec<ObjectId> = doc
            .get(*id)
            .map(|o| sources_of(doc, o).iter().map(|s| s.id).collect())
            .unwrap_or_default();
        let got = if sources.is_empty() {
            vec![*id]
        } else {
            // The sources of an outline may be projections themselves.
            sources
                .into_iter()
                .map(|s| crate::projection::redirect_one(doc, s))
                .collect()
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
    pub by_source: BTreeMap<ObjectId, Vec<ObjectId>>,
    /// The objects an outline greys ([`greyed`]).
    pub greyed: BTreeMap<ObjectId, ObjectId>,
}

/// The links of `doc`, read in one pass.
pub fn links(doc: &Document) -> Links {
    let mut out = Links {
        greyed: greyed(doc),
        ..Links::default()
    };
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

/// Every object a linked outline greys, with the first such outline in
/// document order: an outline that lists the object and leaves it uncut
/// (its `cut_original` off). An object several outlines list is cut only
/// when all of them say "Cut the original too", so one greying outline is
/// enough.
/// Only the sources [`sources_of`] gives count: they exist and are not
/// outlines.
pub fn greyed(doc: &Document) -> BTreeMap<ObjectId, ObjectId> {
    let mut out = BTreeMap::new();
    if !doc.objects.iter().any(|o| o.offset.is_some()) {
        return out;
    }
    let plain: std::collections::BTreeSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.offset.is_none())
        .map(|o| o.id)
        .collect();
    for o in &doc.objects {
        let Some(offset) = o.offset.as_ref().filter(|f| !f.cut_original) else {
            continue;
        };
        for s in offset.sources.iter().filter(|s| plain.contains(&s.object)) {
            out.entry(s.object).or_insert(o.id);
        }
    }
    out
}

/// What the one cut rule ([`is_cut`]) reads of a document besides the
/// object itself.
#[derive(Debug, Clone, Default)]
pub struct LeftOut {
    /// Originals a linked outline greys, with that outline (as [`greyed`]
    /// gives them).
    pub greyed: BTreeMap<ObjectId, ObjectId>,
    /// Members of Auto-arrange groups that do not fit, with their group
    /// ([`Document::overflow_leaves`]), and the linked outlines whose
    /// every source is such a member, with the group of the first.
    pub overflow: BTreeMap<ObjectId, ObjectId>,
}

/// What of `doc` is left out of the cut besides the objects' own
/// switches: the greyed originals, the overflow of Auto-arrange groups
/// and the outlines that follow only overflow ([`built_from`]).
pub fn left_out(doc: &Document) -> LeftOut {
    let mut overflow = doc.overflow_leaves();
    if !overflow.is_empty() {
        let only_overflow: Vec<(ObjectId, ObjectId)> = doc
            .objects
            .iter()
            .filter(|o| o.offset.is_some() && !overflow.contains_key(&o.id))
            .filter_map(|o| {
                let sources = sources_of(doc, o);
                let first = overflow.get(&sources.first()?.id).copied()?;
                sources
                    .iter()
                    .all(|s| overflow.contains_key(&s.id))
                    .then_some((o.id, first))
            })
            .collect();
        overflow.extend(only_overflow);
    }
    LeftOut {
        greyed: greyed(doc),
        overflow,
    }
}

/// Whether `o` is cut: shown, its Cut switch on, not a test cut on its
/// own already (`cut_alone`, left out until it is put back), not greyed
/// by a linked outline ([`greyed`]) and not waiting under the frame of an
/// Auto-arrange group it does not fit in. The one rule of what is cut; a
/// caller that asks for many objects reads [`left_out`] once and uses
/// [`is_cut`].
pub fn object_is_cut(doc: &Document, o: &Object) -> bool {
    is_cut(o, &left_out(doc))
}

/// [`object_is_cut`] with the document's [`left_out`] read already.
pub fn is_cut(o: &Object, left: &LeftOut) -> bool {
    !o.cut_alone && is_cut_or_was(o, left)
}

/// [`is_cut`], and also a test cut on its own already: it is out of the
/// job, but its cut lies on the material.
pub fn is_cut_or_was(o: &Object, left: &LeftOut) -> bool {
    o.visible
        && o.cut_enabled
        && !left.greyed.contains_key(&o.id)
        && !left.overflow.contains_key(&o.id)
}

/// Whether the person set `o` to Skip (its Cut switch off). Not
/// whether it is cut ([`object_is_cut`]): a greyed original, one waiting
/// under an auto group's frame or a test cut on its own is not skipped.
/// For what follows the person's choice rather than the cut, such as the
/// words a copy gives other apps.
pub fn skipped_by_person(o: &Object) -> bool {
    !o.cut_enabled
}

/// What the linked outline that greys an original does on the cut. The
/// original is never cut, so its reason ([`greyed_reason`]) says whether
/// the outline is cut in its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutlineCut {
    /// The outline is cut instead of the original.
    Cut,
    /// The outline is hidden: neither is cut.
    Hidden,
    /// The outline is set to Skip: neither is cut.
    Skipped,
    /// The outline's last build left nothing of it: neither is cut.
    Empty,
}

impl OutlineCut {
    /// The state of an outline that is shown (`visible`), cut when shown
    /// (`is_cut`, the one rule of [`is_cut`]) with its settings `offset`,
    /// whose last build may have left nothing. Hidden comes first, then
    /// skipped, then empty.
    pub fn from_parts(
        visible: bool,
        is_cut: bool,
        offset: Option<&flatcraft_core::offset::Offset>,
    ) -> Self {
        let vanished = offset
            .and_then(|f| f.basis.0.as_ref())
            .is_some_and(|b| b.facts.vanished);
        if !visible {
            Self::Hidden
        } else if !is_cut {
            Self::Skipped
        } else if vanished {
            Self::Empty
        } else {
            Self::Cut
        }
    }

    /// The state of the linked outline `outline` (never greyed itself).
    pub fn of(outline: &Object) -> Self {
        Self::from_parts(
            outline.visible,
            is_cut(outline, &LeftOut::default()),
            outline.offset.as_ref(),
        )
    }
}

/// The linked outline that leaves an original uncut ([`greyed`]): its id,
/// its name and what it does on the cut.
#[derive(Debug, Clone, PartialEq)]
pub struct GreyedBy {
    pub id: ObjectId,
    pub name: String,
    pub outline: OutlineCut,
}

impl GreyedBy {
    /// The outline `id` of `doc` that greys an original.
    pub fn of(doc: &Document, id: ObjectId) -> Self {
        let o = doc.get(id);
        Self {
            id,
            name: o.map(|o| o.name.clone()).unwrap_or_default(),
            outline: o.map_or(OutlineCut::Cut, OutlineCut::of),
        }
    }
}

/// Why a greyed original is not cut, for the job's warning and the
/// window's hover cards alike: `outline` is the greying outline's name.
pub fn greyed_reason(outline: &str, state: OutlineCut) -> String {
    match state {
        OutlineCut::Cut => format!(
            "Its outline '{outline}' is cut instead. Switch on 'Cut the original too' on the outline to cut both."
        ),
        OutlineCut::Hidden => format!(
            "Its outline '{outline}' is hidden, so neither is cut. Show the outline, or switch on 'Cut the original too' on it."
        ),
        OutlineCut::Skipped => format!(
            "Its outline '{outline}' is set to Skip, so neither is cut. Include the outline again, or switch on 'Cut the original too' on it."
        ),
        OutlineCut::Empty => format!(
            "Its outline '{outline}' has nothing left to cut, so neither is cut. Change the outline's distance or side, or switch on 'Cut the original too' on it."
        ),
    }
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
    // The outline is plain already, so only another one counts.
    let still = greyed(doc);
    let mut skipped = Vec::new();
    for s in &offset.sources {
        if still.contains_key(&s.object) {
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

/// `units` with the units that hold the sources of every linked outline in
/// them, joined as [`joined`] does: what a pattern of those units copies
/// as one piece, so that each copy of an outline has copies of its sources
/// to follow. In the order of the first unit of each entry; the units of
/// an entry keep the order they were given in, the added ones last.
pub(crate) fn with_sources(doc: &Document, units: &[ObjectId]) -> Vec<Vec<ObjectId>> {
    use crate::commands::{unit_leaves, units_of};
    let mut all = units.to_vec();
    let mut held: Vec<ObjectId> = units.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
    for unit in units {
        for leaf in unit_leaves(doc, *unit) {
            let Some(o) = doc.get(leaf).filter(|o| o.offset.is_some()) else {
                continue;
            };
            let sources: Vec<ObjectId> = sources_of(doc, o)
                .iter()
                .map(|s| s.id)
                .filter(|id| !held.contains(id))
                .collect();
            for u in units_of(doc, &sources) {
                held.extend(unit_leaves(doc, u));
                all.push(u);
            }
        }
    }
    joined(doc, &all)
}

/// Brings the linked outlines among the copies of one copy step along:
/// `pairs` are (original, copy) of every object the step made. A copy of
/// an outline whose sources were all copied in the step follows those
/// copies ([`relink_outline`]). A copy of an outline without all its
/// sources becomes a plain shape, [`rebase`]d so it stays where it is.
///
/// [`rebase`]: super::object::rebase
pub fn remap_copies(doc: &mut Document, pairs: &[(ObjectId, ObjectId)]) {
    let copy_of = |id: ObjectId| pairs.iter().find(|(o, _)| *o == id).map(|(_, c)| *c);
    for &(original, copy) in pairs {
        let transform = doc.get(original).map(|o| o.transform);
        let Some(o) = doc.get_mut(copy).filter(|o| o.offset.is_some()) else {
            continue;
        };
        let follows = transform.is_some_and(|t| relink_outline(o, t, &copy_of));
        if !follows {
            o.offset = None;
            super::object::rebase(o);
        }
    }
}

/// Makes `o`, a copy of a linked outline whose original had the transform
/// `original`, follow the copies of its sources: `copy_of` gives the copy
/// of an object, if it was copied. When every source was copied, its
/// sources and the record of its last build name the copies, it has no
/// link group, and its transform is `original`, so the follow pass carries
/// it by the motion of the source copies (a rigid copy keeps the
/// original's geometry, with no new build); returns true. Otherwise `o`
/// stays as it is and the caller makes it a plain shape; returns false.
pub(crate) fn relink_outline(
    o: &mut Object,
    original: Transform,
    copy_of: &dyn Fn(ObjectId) -> Option<ObjectId>,
) -> bool {
    let Some(offset) = o.offset.as_mut() else {
        return false;
    };
    let Some(copied) = offset
        .source_ids()
        .iter()
        .map(|s| copy_of(*s))
        .collect::<Option<Vec<ObjectId>>>()
    else {
        return false;
    };
    for (s, c) in offset.sources.iter_mut().zip(copied) {
        s.object = c;
    }
    if let Some(built) = offset.basis.0.as_mut() {
        for at in &mut built.sources {
            if let Some(c) = copy_of(at.id) {
                at.id = c;
            }
        }
    }
    o.link_group = None;
    o.transform = original;
    true
}

/// Before the shapes of an opened document are rebuilt: every linked
/// outline this FlatCraft cannot follow becomes a plain shape, with a
/// warning in `warnings`. That is one whose source list is empty, names an
/// object that is not there, names one twice or names a linked outline
/// ("lost its original"), and one whose settings [`Offset::check`]
/// refuses (never clamped). Nothing is written to its sources. Its local
/// mm are [`rebase`]d (when its saved box and frame are usable numbers),
/// so its saved bytes rebuild it like any SVG, in the same place.
/// Decided on the document as loaded, so the order in the file does not
/// matter.
///
/// [`Offset::check`]: flatcraft_core::offset::Offset::check
/// [`rebase`]: super::object::rebase
pub fn detach_broken_on_open(doc: &mut Document, warnings: &mut Vec<String>) {
    let linked: std::collections::BTreeSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.offset.is_some())
        .map(|o| o.id)
        .collect();
    let all: std::collections::BTreeSet<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
    let mut broken: Vec<(ObjectId, String)> = Vec::new();
    for o in &doc.objects {
        let Some(offset) = o.offset.as_ref() else {
            continue;
        };
        let ids = offset.source_ids();
        let lost = ids.is_empty()
            || ids
                .iter()
                .enumerate()
                .any(|(i, id)| !all.contains(id) || linked.contains(id) || ids[..i].contains(id));
        let warning = if lost {
            format!(
                "'{}' lost its original, so it is a plain shape now.",
                o.name
            )
        } else if let Err(why) = offset.check() {
            format!(
                "'{}' has outline settings this FlatCraft cannot use ({why}), so it is a plain shape now.",
                o.name
            )
        } else {
            continue;
        };
        broken.push((o.id, warning));
    }
    for (id, warning) in broken {
        if let Some(o) = doc.get_mut(id) {
            o.offset = None;
            if usable(o.local_bounds) && usable(o.frame) {
                super::object::rebase(o);
            }
        }
        warnings.push(warning);
    }
}

/// A saved box whose corners are finite.
fn usable(r: kurbo::Rect) -> bool {
    [r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite())
}

/// After the shapes of an opened document are rebuilt: every linked
/// outline is built from its sources ([`build`]), so it has its geometry
/// and the record of its build right after the open, and the first
/// command finds nothing to catch up with. An outline is never a source
/// ([`detach_broken_on_open`] ran first), so one level is enough and the
/// order in the file does not matter.
///
/// [`build`]: super::object::build
pub fn rebuild_on_open(doc: &mut Document) {
    let overflow = doc.overflow_leaves();
    for i in 0..doc.objects.len() {
        if doc.objects[i].offset.is_none() {
            continue;
        }
        let mut o = doc.objects[i].clone();
        let sources = built_from(doc, &o, &overflow);
        super::object::build(&mut o, &sources);
        doc.objects[i] = o;
    }
}
