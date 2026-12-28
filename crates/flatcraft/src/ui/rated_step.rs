//! From a cut in the log back to the design and the step it was made from,
//! so "It didn't cut right..." in "How did it go?" opens the helper for
//! exactly that step. In doubt there is a reason and no guess: the
//! helper's buttons change the step they are about.

use flatcraft_core::document::StepId;
use flatcraft_engine::cutlog::CutEntry;
use flatcraft_engine::session::{DocState, Session};

use super::toasts::Toast;
use super::{FlatCraftApp, Workspace, lock, outcome};

/// The design has a file, and no tab has it.
pub const OPEN_FIRST: &str = "Open the design first, then this can help you.";
/// The design had no file when it was sent, and its tab is closed or was
/// one of an earlier run of FlatCraft.
pub const CLOSED_UNSAVED: &str =
    "This design was not saved when it was cut, so FlatCraft cannot find it any more.";
/// The cut was cut together from the cut list.
pub const JOINED: &str = "This job was cut together from your cut list, so it has no single project. Open the project of the design in question and change its values in Prepare.";
/// The step is gone, is another one now, or an old entry does not say
/// which one it was.
pub const STEP_CHANGED: &str = "This step was changed or removed since the cut, so FlatCraft cannot tell what went wrong with it.";

/// The step of an open document that made a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RatedStep {
    pub doc_id: u64,
    pub step: u32,
}

/// The step that made the run `index` of the cut `entry`, as it is open
/// now, or why there is none to help with.
pub fn find(s: &Session, entry: &CutEntry, index: u32) -> Result<RatedStep, &'static str> {
    if !entry.designs.is_empty() {
        return Err(JOINED);
    }
    let (doc, sent_at) = open_doc(s, entry).ok_or(if entry.path.is_some() {
        OPEN_FIRST
    } else {
        CLOSED_UNSAVED
    })?;
    // The id alone does not name the step: the id of a removed last step
    // goes to the next new one, and its name and material often too. A
    // step added after the cut is never it; in a tab the cut was not sent
    // from, no step added there is.
    entry
        .steps
        .get(index as usize)
        .and_then(|cut| {
            let step = doc.document.job.step(StepId(cut.step_id?))?;
            let added_since = doc
                .step_added_at(step.id)
                .is_some_and(|at| sent_at.is_none_or(|sent| at > sent));
            (!added_since
                && step.name == cut.name
                && step.material_id == cut.material_id
                && step.tool == cut.tool)
                .then_some(RatedStep {
                    doc_id: doc.id(),
                    step: step.id.0,
                })
        })
        .ok_or(STEP_CHANGED)
}

/// [`find`] for the cut `entry` of the log, or for `loaded`, the Journal's
/// copy of it.
pub fn find_logged(
    s: &Session,
    entry: &str,
    loaded: Option<&CutEntry>,
    index: u32,
) -> Result<RatedStep, &'static str> {
    match loaded {
        Some(e) => find(s, e, index),
        None => {
            let log = s.cut_log();
            find(s, log.get(entry).ok_or(outcome::NOT_IN_JOURNAL)?, index)
        }
    }
}

/// The open document `entry` was cut from: the tab it was sent from in
/// this session, which needs no file, with its revision at the click, else
/// the tab of its file.
fn open_doc<'a>(s: &'a Session, entry: &CutEntry) -> Option<(&'a DocState, Option<u64>)> {
    let sent_from = s.jobs.sent_from(&entry.id).and_then(|at| {
        let doc = s.docs.iter().find(|d| d.id() == at.doc_id)?;
        Some((doc, Some(at.revision)))
    });
    sent_from.or_else(|| {
        let doc = super::recipes::doc_of_file(s, entry.path.as_deref()?)?;
        Some((doc, None))
    })
}

impl FlatCraftApp {
    /// Opens "It didn't cut right..." for the step that made the run
    /// `index` of the cut `entry`: its tab comes to the front, the step is
    /// the active one, in Prepare. The design may have changed since the
    /// button was drawn: then a note says why there is no helper.
    pub(crate) fn troubleshoot_rated(
        &mut self,
        entry: &str,
        index: u32,
        loaded: Option<&CutEntry>,
    ) {
        let found = find_logged(&lock(&self.session), entry, loaded, index);
        let RatedStep { doc_id, step } = match found {
            Ok(r) => r,
            Err(why) => {
                self.toast(Toast::info(why));
                return;
            }
        };
        if lock(&self.session).doc().id() != doc_id {
            super::inside::leave(&mut self.ui.prepare);
            let switch = serde_json::json!({ "doc_id": doc_id });
            if self.execute("document.switch", switch).is_none() {
                return;
            }
        }
        if lock(&self.session).doc().document.active_step().0 != step {
            let show = serde_json::json!({ "id": step, "active": true });
            if self.execute("steps.show", show).is_none() {
                return;
            }
        }
        self.ui.workspace = Workspace::Prepare;
        self.ui.troubleshoot.open();
    }
}
