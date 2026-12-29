//! `object.copy` and `object.cut` fill the session's object clipboard,
//! `object.paste` inserts it into the active document (see
//! [`crate::clipboard`]).

use flatcraft_core::document::ObjectId;
use kurbo::{Point, Rect, Vec2};
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::{DUPLICATE_STEP_MM, IdsParams};
use super::{
    check_node, command, common_box, cutting_area, ids_json, knife_of, rect_json, resolve_units,
    translate,
};
use crate::auto_group::nesting_text;
use crate::clipboard::{Clipboard, NOTHING_TO_PASTE, insert, paste_shift};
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
    description: "Copies objects to the clipboard, for object.paste. The clipboard is one per session and shared by all open documents: a copy made in one document can be pasted into another. It is not saved and not part of undo, and each copy or cut replaces what it held. Ids work as in object.duplicate: a group id is the whole group with its nested groups, an object picked inside a group is only itself (unless all of its group's objects are picked: then the whole group), and an empty ids list means the current selection. object.copy changes no document and records no undo step. Returns {count (objects copied), bounds_mm: {x0,y0,x1,y1} (their box together in mm, an Auto-arrange or Auto-copy group by its frame)}. document.state shows the clipboard.",
);

command!(
    ObjectCut,
    id: "object.cut",
    title: "Cut",
    mutates: true,
    params: IdsParams,
    run: run_cut,
    description: "Copies objects to the clipboard, as object.copy does, then deletes them from the document, in one undo step. The clipboard is one per session and shared by all open documents; it is not saved and not part of undo, so undo brings the objects back while the clipboard keeps them. Ids work as in object.duplicate: a group id is the whole group with its nested groups, an object picked inside a group is only itself (unless all of its group's objects are picked: then the whole group), and an empty ids list means the current selection. Returns {count (objects cut), bounds_mm: {x0,y0,x1,y1} (their box together in mm, an Auto-arrange or Auto-copy group by its frame), deleted: [id] (the objects deleted)}. See object.paste and document.state. In an Auto-copy group (see group.auto_copy), cutting one copy, or one object of a copy, is refused with \"The Auto-copy group makes its copies itself. Set a count or change the frame.\"",
);

/// The refusal of a paste that would put objects too far from the mat.
pub(crate) const TOO_FAR: &str =
    "The pasted objects would land more than 1 km from the mat. Paste them somewhere closer.";

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PasteParams {
    /// true pastes exactly where the objects were copied or cut from (default false).
    #[serde(default)]
    pub in_place: bool,
    /// Puts the top-left of the pasted block at this point [x, y] in mm (origin the 0,0 of the grid printed on the mat, y down). Not together with in_place.
    #[schemars(inner(range(min = -1000000, max = 1000000)))]
    pub at_mm: Option<[f64; 2]>,
    /// Which point of the block's box lands on at_mm: top_left (default) or centre.
    pub anchor: Option<super::paste::PasteAnchor>,
    /// The group the pasted objects join; leave out (or null) for the top level.
    pub group_id: Option<u64>,
}

fn run_paste(s: &mut Session, p: PasteParams, _: Origin) -> Result<Value, CommandError> {
    // Cheap: the shapes and sources are shared `Arc`s.
    let Some(mut clip) = s.clipboard.clone() else {
        return Err(CommandError::Refused(NOTHING_TO_PASTE.into()));
    };
    if p.in_place && p.at_mm.is_some() {
        return Err(CommandError::InvalidParams(
            "give in_place or at_mm, not both".into(),
        ));
    }
    let at = match p.at_mm {
        Some([x, y]) if x.is_finite() && y.is_finite() => Some(Point::new(x, y)),
        Some(_) => {
            return Err(CommandError::InvalidParams(
                "at_mm must be two numbers".into(),
            ));
        }
        None => None,
    };
    let parent = p.group_id.map(ObjectId);
    let doc = &s.doc().document;
    if let Some(g) = parent {
        check_node(doc, g)?;
        if doc.group_node(g).is_none() {
            return Err(CommandError::InvalidParams(format!(
                "{} is an object, not a group",
                g.0
            )));
        }
        // No auto group inside another one.
        let tree = doc.tree();
        if (tree.is_auto(g) || tree.auto_of(g).is_some()) && clip.holds_auto() {
            return Err(CommandError::Refused(
                nesting_text(
                    tree.is_auto_copy(g) || tree.auto_copy_of(g).is_some(),
                    clip.holds_copy(),
                )
                .into(),
            ));
        }
    }
    let knife = knife_of(s);
    let (shift, placed) = if let Some(at) = at {
        let anchor = p.anchor.unwrap_or(super::paste::PasteAnchor::TopLeft);
        (at - anchor.point(clip.bounds), "at")
    } else if p.in_place {
        (Vec2::ZERO, "same")
    } else {
        let [dx, dy] = DUPLICATE_STEP_MM;
        let (shift, k) = paste_shift(doc, &clip, Vec2::new(dx, dy), knife, cutting_area(s).ok());
        (shift, if k == 0 { "same" } else { "offset" })
    };
    let same_doc = clip.from_doc_id == s.doc().id();
    if !same_doc {
        // The hands that were gone from that document are not known here.
        s.names(clip.from_doc_id).put_into(&mut clip.content);
    }
    let st = s.doc_mut();
    let new = insert(&mut st.document, &clip, shift, parent, same_doc);
    // Pasted objects go into the active step, wherever they came from.
    crate::steps::place_new(&mut st.document, &new.leaves);
    // The pasted outlines that follow their sources are not moved yet:
    // the follow pass moves them by `shift` with their sources, after the
    // command. Checked and measured where they will be.
    let follows = |doc: &flatcraft_core::document::Document| {
        new.leaves
            .iter()
            .any(|id| doc.get(*id).is_some_and(|o| o.offset.is_some()))
    };
    let mut moved = None;
    if follows(&st.document) {
        let mut doc = st.document.clone();
        for id in &new.leaves {
            if let Some(o) = doc.get_mut(*id)
                && o.offset.is_some()
            {
                translate(o, shift);
            }
        }
        moved = Some(doc);
    }
    let placed_doc = moved.as_ref().unwrap_or(&st.document);
    if new
        .leaves
        .iter()
        .any(|id| placed_doc.get(*id).is_some_and(|o| !o.placement_is_valid()))
    {
        return Err(CommandError::Refused(TOO_FAR.into()));
    }
    let bounds = common_box(placed_doc, &new.units, knife).unwrap_or(Rect::ZERO);
    st.selection = new.leaves.iter().copied().collect();
    Ok(json!({
        "ids": ids_json(&new.units),
        "objects": ids_json(&new.leaves),
        "bounds_mm": rect_json(bounds),
        "placed": placed,
    }))
}

command!(
    ObjectPaste,
    id: "object.paste",
    title: "Paste",
    mutates: true,
    params: PasteParams,
    run: run_paste,
    description: "Pastes what object.copy or object.cut put on the clipboard into the active document as new objects with new ids, in one undo step; the new objects become the selection and go into the active step (see steps.list). The clipboard is one per session, so this works in any open document: to paste into another one, make it active first with document.switch. The clipboard stays as it is and can be pasted again. Three places: in_place true (default false) pastes exactly where the objects were copied or cut from; at_mm [x, y] (mm, origin the 0,0 of the grid printed on the mat, y down) puts the top-left of the pasted block's box there (anchor centre: the centre of the box); with neither, they land where they were unless an object of the active document already lies exactly there (the same box), or the frame of an Auto-arrange or Auto-copy group already there overlaps the frame of one they hold, then they step aside by [10, 10] mm, as often as needed (at most 500 steps), so a paste never lands exactly on a copy that is already there: a copy then paste steps aside, a cut then paste lands in place, and each further paste steps once more. When such a step is needed and the clipboard holds an Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy), the whole block moves so that the frame of its first such group lands on the nearest free spot of the cutting area instead, as object.duplicate places a copy of one; with no free spot, that frame goes right of the original one, at the same height, and further right past frames already there, so it never lands on an earlier paste or on its original. With several such groups, only the first gets a free spot: the others move with the block. Giving both in_place and at_mm is refused. Groups come along as new groups, an Auto-arrange or Auto-copy group with its settings and its frame, which moves with the block. An object copied on its own from inside a group is pasted on its own, as it looks; one an Auto-arrange group had turned, pasted back into that group in the same document, stays turned by it, as object.duplicate keeps it. group_id puts the pasted objects and groups into that group (default: the top level); into an Auto-arrange group, the group then arranges them, so bounds_mm is where the block landed before that. An Auto-arrange group, or a group that holds one, cannot go into an Auto-arrange group or a group inside one: refused with \"An Auto-arrange group cannot go into another Auto-arrange group.\" (an Auto-copy group, or a group that holds one: \"An Auto-copy group cannot go into an Auto-arrange group.\") and nothing changes. Links: linked copies (see object.copies) pasted together stay linked to each other. Pasted into the document they came from, they join their set again while a member of it still has the same shared values; otherwise (another document, or the set changed since the copy) they form a new set of their own, and a single one is no linked copy. A linked outline (see object.offset) pasted together with all its sources follows the new copies of them; pasted without all of them, it is a plain shape with its current outline. A pasted test pattern does not keep the mark of a one-off send (see job.put_back), so it is not left out of the next full send as already cut; it keeps its own visible and cut_enabled settings. The source files of the objects come with them and are saved with the project they are pasted into. With an empty clipboard it is refused with \"Nothing to paste yet. Copy or cut objects first.\" A paste that would put objects more than 1 km from the mat is refused and adds nothing. Returns {ids: [new id] (the new units: objects and groups, in the clipboard's order), objects: [new id] (every new object), bounds_mm: {x0,y0,x1,y1} (the pasted block's box, an Auto-arrange or Auto-copy group by its frame), placed: same|offset|at (same: where they were, offset: stepped aside, at: at at_mm)}. A pasted Auto-copy group (see group.auto_copy) gets linked sets of its own, also in the document it came from: its copies are linked with each other, not with those of the original group. Pasting into an Auto-copy group (group_id) is refused with \"An Auto-copy group only holds copies of its own object.\"",
);
