//! What FlatCraft's Copy gives other apps: the cut lines of the copied
//! objects as SVG and PDF, cropped to their box ([`crate::export::selection`]),
//! and the words of the copied text objects as plain text.
//!
//! The work is split in two. [`snapshot`] runs under the session lock and
//! is cheap: it takes the job input without building its cut geometry.
//! [`CopySnapshot::outgoing`] builds the geometry (when the document's
//! cache does not have it) and writes the bytes, off the lock, on the
//! window's clipboard worker.

use flatcraft_core::document::ObjectId;

use crate::commands::{resolve_units, unit_leaves};
use crate::export;
use crate::job::JobInput;
use crate::session::{CommandError, Session};

/// What a copy hands to the clipboard worker: taken under the lock,
/// turned into bytes off it.
pub struct CopySnapshot {
    /// The job input without its cut geometry; `None` when the document
    /// has no plotter or material FlatCraft knows (then no shapes go out).
    input: Option<JobInput>,
    /// The copied objects, in document order.
    ids: Vec<ObjectId>,
    /// The words of the copied text objects that are shown and not set to
    /// Skip cutting, in document order.
    words: Vec<String>,
}

/// The bytes other apps get from a copy. `None` for what the copy has
/// none of.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outgoing {
    pub svg: Option<String>,
    pub pdf: Option<Vec<u8>>,
    pub text: Option<String>,
}

/// The snapshot of a copy of `ids` in the active document. Ids resolve as
/// in `object.copy`: a group id is the whole group, an empty list is the
/// selection. Cheap: the cut geometry is not built here.
pub fn snapshot(s: &Session, ids: &[u64]) -> Result<CopySnapshot, CommandError> {
    let (_, units) = resolve_units(s, ids)?;
    let doc = &s.doc().document;
    let leaves: std::collections::BTreeSet<ObjectId> =
        units.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
    let copied = || doc.objects.iter().filter(|o| leaves.contains(&o.id));
    // The words follow what the person sees and chose, not the cut: a
    // text a linked outline greys still gives them; hidden and skipped
    // texts do not, as export leaves them out.
    let words = copied()
        .filter(|o| o.visible && !crate::offset::links::skipped_by_person(o))
        .filter_map(|o| o.text.as_ref().map(|t| t.string.clone()))
        .collect();
    Ok(CopySnapshot {
        input: JobInput::unbuilt(s).ok(),
        ids: copied().map(|o| o.id).collect(),
        words,
    })
}

impl CopySnapshot {
    /// The bytes for other apps. Slow: it may build the cut geometry, so
    /// the window runs it on its clipboard worker. The text is the words of
    /// each text object, one block each, blocks apart by a blank line.
    pub fn outgoing(self) -> Outgoing {
        let doc = self
            .input
            .as_ref()
            .and_then(|input| export::selection(input, &self.ids));
        Outgoing {
            svg: doc.as_ref().map(export::svg::write),
            pdf: doc.as_ref().map(export::pdf::write),
            text: (!self.words.is_empty()).then(|| self.words.join("\n\n")),
        }
    }
}
