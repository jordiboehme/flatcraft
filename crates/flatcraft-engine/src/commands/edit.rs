//! Undo and redo.

use std::collections::BTreeMap;

use flatcraft_core::document::{Document, ObjectId};
use serde::Deserialize;
use serde_json::{Value, json};

use super::command;
use crate::auto_group::copies;
use crate::session::{CommandError, DocState, Origin, Session};

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryParams {
    /// Stable id of the open document (see document.state). Default: the active document.
    pub doc_id: Option<u64>,
}

fn history_target(s: &mut Session, doc_id: Option<u64>) -> Result<&mut DocState, CommandError> {
    let index = match doc_id {
        Some(id) => s.doc_index(id)?,
        None => s.active,
    };
    Ok(&mut s.docs[index])
}

/// Carries `cut_alone` (a test cut on its own, left out of the job) from
/// `before`, the document as it is, into `after`, the one undo or redo
/// brings back, by object id: marking and putting back are no undo
/// steps, so taking back an unrelated step never brings a test back into
/// the job, nor leaves one out again. An object only `after` has keeps
/// its own.
pub(crate) fn carry_cut_alone(before: &Document, after: &mut Document) {
    let now: BTreeMap<ObjectId, bool> =
        before.objects.iter().map(|o| (o.id, o.cut_alone)).collect();
    for o in &mut after.objects {
        if let Some(cut_alone) = now.get(&o.id) {
            o.cut_alone = *cut_alone;
        }
    }
}

/// Carries the step view (the active and the hidden steps) from
/// `before`, the document as it is, into `after`, the one undo or redo
/// brings back: showing a step is no undo step, so undo never changes
/// which step the person works on. Steps `after` does not have are
/// dropped from the view ([`Document::prune_step_view`]): step ids are
/// used again, and a step added later must not start hidden or active.
pub(crate) fn carry_step_view(before: &Document, after: &mut Document) {
    after.step_view = before.step_view.clone();
    after.prune_step_view();
}

fn run_undo(s: &mut Session, p: HistoryParams, _: Origin) -> Result<Value, CommandError> {
    let st = history_target(s, p.doc_id)?;
    let current = st.document.clone();
    let was = st.job_before_history();
    let mut previous = st
        .undo
        .undo(current)
        .ok_or_else(|| CommandError::Refused("there is nothing to undo".into()))?;
    carry_cut_alone(&st.document, &mut previous);
    carry_step_view(&st.document, &mut previous);
    // An Auto-copy group selected whole stays selected whole when the
    // step brings copies back.
    let whole = copies::whole_selected(&st.document, &st.selection);
    st.set_document(previous);
    st.history = Some((st.revision(), was));
    st.dirty = true;
    st.prune_selection();
    copies::select_whole(&st.document, &whole, &mut st.selection);
    Ok(json!({ "can_undo": st.undo.can_undo(), "can_redo": st.undo.can_redo() }))
}

command!(
    EditUndo,
    id: "edit.undo",
    title: "Undo",
    mutates: false,
    session: true,
    params: HistoryParams,
    run: run_undo,
    description: "Undoes the last change to the active document, or to the one with doc_id (every object, arrange and job command is one step). Refused when there is nothing to undo. Returns {can_undo, can_redo}.",
);

fn run_redo(s: &mut Session, p: HistoryParams, _: Origin) -> Result<Value, CommandError> {
    let st = history_target(s, p.doc_id)?;
    let current = st.document.clone();
    let was = st.job_before_history();
    let mut next = st
        .undo
        .redo(current)
        .ok_or_else(|| CommandError::Refused("there is nothing to redo".into()))?;
    carry_cut_alone(&st.document, &mut next);
    carry_step_view(&st.document, &mut next);
    // An Auto-copy group selected whole stays selected whole when the
    // step brings copies back.
    let whole = copies::whole_selected(&st.document, &st.selection);
    st.set_document(next);
    st.history = Some((st.revision(), was));
    st.dirty = true;
    st.prune_selection();
    copies::select_whole(&st.document, &whole, &mut st.selection);
    Ok(json!({ "can_undo": st.undo.can_undo(), "can_redo": st.undo.can_redo() }))
}

command!(
    EditRedo,
    id: "edit.redo",
    title: "Redo",
    mutates: false,
    session: true,
    params: HistoryParams,
    run: run_redo,
    description: "Redoes the last undone change of the active document, or of the one with doc_id. Refused when there is nothing to redo. Returns {can_undo, can_redo}.",
);
