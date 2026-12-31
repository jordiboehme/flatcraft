//! Arrange once by shape for the window: worked out off the lock on a
//! snapshot and kept, so that the person sees it before anything moves and OK
//! stores exactly what was shown.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use flatcraft_core::document::{Document, ObjectId};
use kurbo::Affine;
use serde_json::Value;

use super::{Key, begin, closed, compute, lock, run_known};
use crate::by_shape::{Saved, WhyBoxes};
use crate::commands::arrange::AUTO;
use crate::commands::{arrange_bounds, cutting_area, knife_of};
use crate::earlier::around::Around;
use crate::handwriting::Pace;
use crate::session::{CommandError, DocState, Origin, Session, TwinBase};

/// What `arrange.auto` would do to a design. Nothing of it is in the design
/// before [`ArrangePreview::store`].
pub struct ArrangePreview {
    key: Key,
    ticked: Around,
    /// The selection, when it says what is arranged.
    selection: Option<BTreeSet<ObjectId>>,
    base: TwinBase,
    twin: DocState,
    reply: Value,
    ghosts: Vec<(u64, Affine)>,
    saved: Option<Saved>,
}

impl std::fmt::Debug for ArrangePreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArrangePreview")
            .field("key", &self.key)
            .field("reply", &self.reply)
            .finish_non_exhaustive()
    }
}

/// What `arrange.auto` with `params` does to the open design `doc_id`, without
/// doing it. The lock is held only for the snapshot. `pace` stops it, then it
/// is refused.
pub fn preview_arrange(
    session: &Mutex<Session>,
    doc_id: u64,
    params: Value,
    pace: Arc<Pace>,
) -> Result<ArrangePreview, CommandError> {
    crate::earlier::around::catch_up_in(session, Some(doc_id), false);
    let (mut scratch, key, ticked, selection, base, hook) = {
        let mut s = lock(session);
        // A run of moves goes on: its end is a change, and asks again.
        s.follow_machines();
        let index = s.doc_index(doc_id).map_err(|_| closed(AUTO))?;
        let st = &s.docs[index];
        (
            s.scratch_of(index),
            Key::of(&s, index),
            Around::of(&s, st),
            by_selection(&params).then(|| st.selection.clone()),
            st.twin_base(),
            s.unlocked_hook.clone(),
        )
    };
    scratch.pace = Some(pace);
    let (reply, ghosts, saved) = compute(AUTO, hook, || {
        let before = scratch.doc().document.clone();
        let reply = run_known(&mut scratch, AUTO, params, Origin::User, None)?;
        let after = &scratch.doc().document;
        let saved = saved(&scratch, &reply);
        Ok((reply, ghosts(&before, after), saved))
    })?;
    let twin = scratch.docs.pop();
    Ok(ArrangePreview {
        key,
        ticked,
        selection,
        base,
        twin: twin.expect("a scratch session has one document"),
        reply,
        ghosts,
        saved,
    })
}

/// Whether `params` name no objects, so the selection says which.
fn by_selection(params: &Value) -> bool {
    let ids = params.get("ids").and_then(Value::as_array);
    ids.is_none_or(Vec::is_empty)
}

/// Where the objects go that are not as they were: from the shape of each about
/// its centre, as it is before, to the mat.
fn ghosts(before: &Document, after: &Document) -> Vec<(u64, Affine)> {
    let moved = |o: &flatcraft_core::document::Object| {
        let (was, now) = (before.get(o.id)?.transform, o.transform);
        let turn = (now.rotation_deg - was.rotation_deg).to_radians();
        let there = Affine::translate(now.center_mm.to_vec2()) * Affine::rotate(turn);
        (was != now && o.visible).then_some((o.id.0, there))
    };
    after.objects.iter().filter_map(moved).collect()
}

/// What by shape saved in `s`, whose design is arranged as `reply` says.
fn saved(s: &Session, reply: &Value) -> Option<Saved> {
    if reply["fit_used"] != "shapes" {
        return None;
    }
    let (doc, knife) = (&s.doc().document, knife_of(s));
    let top = cutting_area(s).ok()?.y0;
    let tree = doc.tree();
    let placed = ids(&reply["placed"]);
    let bottom = (placed.iter())
        .flat_map(|id| tree.leaves_of(ObjectId(*id)))
        .filter_map(|id| arrange_bounds(doc.get(id).filter(|o| o.visible)?, knife))
        .map(|b| b.y1)
        .fold(top, f64::max);
    let shorter_mm = reply["shorter_mm"].as_f64()?;
    Some(Saved {
        by_boxes_mm: bottom - top + shorter_mm,
        shorter_mm,
        more: reply["more_placed"].as_u64()? as usize,
    })
}

fn ids(list: &Value) -> Vec<u64> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(Value::as_u64).collect()
}

impl ArrangePreview {
    /// The answer of `arrange.auto`.
    pub fn reply(&self) -> &Value {
        &self.reply
    }

    /// The objects that move, each with the way from its shape about its centre
    /// to its new place on the mat.
    pub fn ghosts(&self) -> &[(u64, Affine)] {
        &self.ghosts
    }

    /// The objects and groups there is no room for.
    pub fn did_not_fit(&self) -> Vec<u64> {
        ids(&self.reply["did_not_fit"])
    }

    /// What it saves against by boxes, when it is by shape.
    pub fn saved(&self) -> Option<Saved> {
        self.saved
    }

    /// Why it is by boxes.
    pub fn why_boxes(&self) -> Option<WhyBoxes> {
        WhyBoxes::of_said(self.reply["why_boxes"].as_str()?)
    }

    /// Stores it in the design it was made for, as one step to undo. `None`,
    /// and nothing is stored, when what it was made from changed meanwhile.
    pub fn store(self, session: &Mutex<Session>) -> Result<Option<Value>, CommandError> {
        let mut s = lock(session);
        begin(&mut s, Origin::User);
        let index = (s.doc_index(self.key.doc_id)).map_err(|_| closed(AUTO))?;
        let st = &s.docs[index];
        let fresh = Key::of(&s, index) == self.key
            && Around::of(&s, st) == self.ticked
            && self.selection.is_none_or(|was| was == st.selection);
        if !fresh {
            return Ok(None);
        }
        s.docs[index].adopt(&self.base, self.twin);
        Ok(Some(self.reply))
    }
}
