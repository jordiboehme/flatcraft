//! The rules of steps: every object is in one step of the job, the
//! members of a group share one step, a linked outline is in the step of
//! its shapes, and new objects go into the active step.

use std::collections::HashMap;

use flatcraft_core::document::{Document, ObjectId, StepId};

use crate::session::CommandError;

/// Refused: a group would hold objects of two steps.
pub const GROUPED: &str =
    "Objects of different steps cannot be grouped. Move them into one step first.";
/// Refused: an outline and its shapes would be in different steps.
pub const OUTLINE: &str =
    "The outline and its shapes must be in the same step. Project the shapes into this step first.";
/// Refused: a bridge was given objects of another step.
pub const BRIDGE: &str = "A bridge only holds objects of its own step.";
/// Refused: the tenth step.
pub const TOO_MANY: &str = "A project has at most 9 steps.";
/// Refused: the only step.
pub const LAST: &str = "The last step cannot be removed.";

/// "Step {id} does not exist."
pub fn missing(id: StepId) -> CommandError {
    CommandError::Refused(format!("Step {} does not exist.", id.0))
}

/// Fails unless the job of `doc` has step `id`.
pub fn exists(doc: &Document, id: StepId) -> Result<(), CommandError> {
    match doc.job.step(id) {
        Some(_) => Ok(()),
        None => Err(missing(id)),
    }
}

/// The step new objects go into: the active step.
pub fn active(doc: &Document) -> StepId {
    doc.active_step()
}

/// Puts the new objects `ids` into the active step. A group id stands
/// for every object in it.
pub fn place_new(doc: &mut Document, ids: &[ObjectId]) {
    let step = active(doc);
    let leaves = if doc.groups.is_empty() {
        ids.to_vec()
    } else {
        doc.tree().expand(ids)
    };
    for id in leaves {
        if let Some(o) = doc.get_mut(id) {
            o.step = step;
        }
    }
}

/// The one step every object of `ids` is in; refused with [`GROUPED`]
/// when they are in different steps. A group id stands for every object
/// in it. `ids` must not be empty.
pub fn check_same_step(doc: &Document, ids: &[ObjectId]) -> Result<StepId, CommandError> {
    let leaves = if doc.groups.is_empty() {
        ids.to_vec()
    } else {
        doc.tree().expand(ids)
    };
    let mut steps = leaves.iter().filter_map(|id| doc.get(*id)).map(|o| o.step);
    let first = steps
        .next()
        .ok_or_else(|| CommandError::InvalidParams("no objects given".into()))?;
    if steps.all(|s| s == first) {
        Ok(first)
    } else {
        Err(CommandError::Refused(GROUPED.into()))
    }
}

/// Why `doc` breaks a rule of steps, or `Ok`: an object in a step the
/// job does not have, a group whose objects are in different steps, or a
/// linked outline that is not in the step of its shapes.
pub fn check(doc: &Document) -> Result<(), String> {
    if let [only] = doc.job.steps.as_slice() {
        // One step: every object must be in it, and nothing else can go
        // wrong.
        return match doc.objects.iter().find(|o| o.step != only.id) {
            Some(o) => Err(format!("Step {} does not exist.", o.step.0)),
            None => Ok(()),
        };
    }
    if let Some(o) = doc.objects.iter().find(|o| doc.job.step(o.step).is_none()) {
        return Err(format!("Step {} does not exist.", o.step.0));
    }
    if !doc.groups.is_empty() {
        let parent: HashMap<ObjectId, Option<ObjectId>> =
            doc.groups.iter().map(|g| (g.id, g.parent)).collect();
        let mut step_of: HashMap<ObjectId, StepId> = HashMap::new();
        for o in &doc.objects {
            let mut at = o.parent;
            // A sound tree has no cycles; the bound guards a broken one.
            for _ in 0..=doc.groups.len() {
                let Some(g) = at else { break };
                if *step_of.entry(g).or_insert(o.step) != o.step {
                    return Err(GROUPED.into());
                }
                at = parent.get(&g).copied().flatten();
            }
        }
    }
    for o in &doc.objects {
        if let Some(f) = &o.offset
            && f.sources
                .iter()
                .filter_map(|s| doc.get(s.object))
                .any(|s| s.step != o.step)
        {
            return Err(OUTLINE.into());
        }
    }
    Ok(())
}

/// The refusal for a command that took `before` to `after` and broke a
/// rule of steps ([`check`]). A document that broke one already (a file
/// edited by hand) is let through, so it can still be repaired.
pub(crate) fn guard(before: &Document, after: &Document) -> Result<(), String> {
    match check(after) {
        Ok(()) => Ok(()),
        Err(_) if check(before).is_err() => Ok(()),
        Err(why) => Err(why),
    }
}
