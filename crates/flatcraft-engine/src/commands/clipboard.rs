//! `object.copy` and `object.cut`: fill the session's object clipboard
//! (see [`crate::clipboard`]).

use serde_json::{Value, json};

use super::object::IdsParams;
use super::{command, ids_json, knife_of, rect_json, resolve_units};
use crate::clipboard::Clipboard;
use crate::session::{CommandError, Origin, Session};

/// The clipboard of the units that `ids` (or the selection) name, taken
/// from the active document, and their objects.
fn take(
    s: &Session,
    ids: &[u64],
) -> Result<(Clipboard, Vec<flatcraft_core::document::ObjectId>), CommandError> {
    let (leaves, units) = resolve_units(s, ids)?;
    let knife = knife_of(s);
    let st = s.doc();
    let clip = Clipboard::take(&st.document, st.id(), &units, knife);
    Ok((clip, leaves))
}

fn run_copy(s: &mut Session, p: IdsParams, _: Origin) -> Result<Value, CommandError> {
    let (clip, _) = take(s, &p.ids)?;
    let out = json!({ "count": clip.count(), "bounds_mm": rect_json(clip.bounds) });
    s.clipboard = Some(clip);
    Ok(out)
}

fn run_cut(s: &mut Session, p: IdsParams, _: Origin) -> Result<Value, CommandError> {
    let (clip, leaves) = take(s, &p.ids)?;
    let st = s.doc_mut();
    for id in &leaves {
        st.document.remove(*id);
        st.selection.remove(id);
    }
    let out = json!({
        "count": clip.count(),
        "bounds_mm": rect_json(clip.bounds),
        "deleted": ids_json(&leaves),
    });
    s.clipboard = Some(clip);
    Ok(out)
}

command!(
    ObjectCopy,
    id: "object.copy",
    title: "Copy",
    mutates: false,
    params: IdsParams,
    run: run_copy,
    description: "Copies objects to the clipboard, for object.paste. The clipboard is one per session and shared by all open documents: a copy made in one document can be pasted into another. It is not saved and not part of undo, and each copy or cut replaces what it held. Ids work as in object.duplicate: a group id is the whole group with its nested groups, an object picked inside a group is only itself, and an empty ids list means the current selection. object.copy changes no document and records no undo step. Returns {count (objects copied), bounds_mm: {x0,y0,x1,y1} (their box together in mm, an Auto-arrange group by its frame)}. document.state shows the clipboard.",
);

command!(
    ObjectCut,
    id: "object.cut",
    title: "Cut",
    mutates: true,
    params: IdsParams,
    run: run_cut,
    description: "Copies objects to the clipboard, as object.copy does, then deletes them from the document, in one undo step. The clipboard is one per session and shared by all open documents; it is not saved and not part of undo, so undo brings the objects back while the clipboard keeps them. Ids work as in object.duplicate: a group id is the whole group with its nested groups, an object picked inside a group is only itself, and an empty ids list means the current selection. Returns {count (objects cut), bounds_mm: {x0,y0,x1,y1} (their box together in mm, an Auto-arrange group by its frame), deleted: [id] (the objects deleted)}. See object.paste and document.state.",
);
