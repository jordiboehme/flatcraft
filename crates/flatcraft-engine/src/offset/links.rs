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
