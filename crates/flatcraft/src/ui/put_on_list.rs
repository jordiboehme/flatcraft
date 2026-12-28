//! "Put on the cut list" in the menus of Layout, Prepare and Recent: a copy
//! of the selected objects, of the whole design, or of the design a job
//! kept, goes on the cut list in Jobs. It sends nothing.
//!
//! The engine says why something cannot go on the list ([`take::why_not`]).
//! [`ListCheck`] asks it once for each state of the project, so the menus
//! can ask in every frame. The click asks again and takes the project as it
//! is at that moment; everything slow happens on the thread that writes the
//! cut list ([`CutListUi::put`](super::jobs::cut_list::CutListUi)).

use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

use flatcraft_core::document::ObjectId;
use flatcraft_engine::cut_list::take;
use flatcraft_engine::session::CommandError;
use flatcraft_mcp::SharedSession;

use super::prepare::Snapshot;
use super::rails::SidePanel;
use super::toasts::{Toast, ToastAction};
use super::{Action, FlatCraftApp, Workspace, lock, person_text};

pub const ITEM: &str = "Put on the cut list";
/// The card of the item for the selected objects.
pub const SELECTED_CARD: &str = "Puts a copy of the selected objects on the cut list in Jobs, as one design. There you collect designs, also from other projects, and cut them together. It sends nothing, and what you change here later does not change the copy.";
/// The card of the item for the whole design, in the Send menu.
pub const WHOLE_CARD: &str = "Puts a copy of the whole design, with its machine and settings, on the cut list in Jobs. There you collect designs, also from other projects, and cut them together. It sends nothing, and what you change here later does not change the copy.";
/// The card of the item for a job under Recent.
pub const JOB_CARD: &str = "Puts a copy of this job's design, with its machine and settings, on the cut list above. Use it to keep a design at hand that you cut again and again. It sends nothing.";
/// The same while one step of the job is picked: a design goes as a whole.
pub const JOB_STEP_CARD: &str = "Puts a copy of the whole design, with all its steps, its machine and settings, on the cut list above. Use it to keep a design at hand that you cut again and again. It sends nothing.";

/// What the note adds for a design that goes to no machine, a simulator's
/// for example: it cannot be ticked.
pub const NO_MACHINE_YET: &str =
    "It has no machine yet. Pick one in Prepare and put it on the list again.";

/// The button of the note.
pub const OPEN_JOBS: &str = "Open Jobs";
pub const OPEN_JOBS_CARD: &str = "Goes to Jobs and shows the cut list, the newest design on top. Tick the designs there that you want to cut together.";

/// The note once the design `name` is on the list, which has `waiting`
/// designs now.
pub fn note_text(name: &str, waiting: usize) -> String {
    let wait = match waiting {
        1 => "1 design waits".to_string(),
        n => format!("{n} designs wait"),
    };
    format!("{name} is on the cut list in Jobs. {wait} there.")
}

/// The note when the design `name` could not go on the list.
pub fn failed_text(name: &str, e: &CommandError) -> String {
    format!("{name} is not on the cut list. {}", why_not_written(e))
}

/// Why a design is not on the list, without saying again that it is not.
pub(super) fn why_not_written(e: &CommandError) -> String {
    match e {
        CommandError::Failed(why) => why.trim_start_matches(take::NOT_WRITTEN).to_string(),
        e => person_text(e),
    }
}

/// What an answer of [`ListCheck`] is for.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    doc_id: u64,
    doc_rev: u64,
    list_rev: u64,
    only: Option<BTreeSet<ObjectId>>,
}

/// How many answers are kept: the menu bar and an open menu may ask for
/// different objects in one frame.
const KEPT: usize = 4;

/// Why something of the open project cannot go on the cut list, asked of
/// the engine only when the project, the list or the question changed.
pub struct ListCheck {
    session: SharedSession,
    known: Mutex<Vec<(Asked, Option<&'static str>)>>,
}

impl std::fmt::Debug for ListCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListCheck").finish_non_exhaustive()
    }
}

impl ListCheck {
    pub fn new(session: SharedSession) -> Self {
        Self {
            session,
            known: Mutex::default(),
        }
    }

    fn why(&self, asked: Asked) -> Option<&'static str> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, why)) = known.iter().find(|(a, _)| *a == asked) {
            return *why;
        }
        let why = take::why_not(&lock(&self.session), asked.doc_id, asked.only.as_ref());
        known.insert(0, (asked, why));
        known.truncate(KEPT);
        why
    }
}

/// Why the item is dimmed for the objects `ids`, or for the whole design.
/// Never call it while holding the session lock.
pub fn why(snap: &Snapshot, ids: Option<&[u64]>) -> Option<&'static str> {
    snap.list_check.why(Asked {
        doc_id: snap.doc_id,
        doc_rev: snap.doc_rev,
        list_rev: snap.cut_list_rev,
        only: ids.map(|ids| ids.iter().map(|id| ObjectId(*id)).collect()),
    })
}

/// What File > Put on the Cut List does in `workspace`: the whole design in
/// Prepare, the selected objects in Layout; `None` while it is dimmed.
pub fn of_menu(workspace: Workspace, snap: &Snapshot) -> Option<Action> {
    let only: Option<Vec<u64>> = match workspace {
        Workspace::Prepare => None,
        Workspace::Layout => Some(snap.selection.iter().copied().collect()),
        _ => return None,
    };
    why(snap, only.as_deref())
        .is_none()
        .then_some(Action::PutOnCutList {
            doc_id: snap.doc_id,
            only,
        })
}

impl FlatCraftApp {
    /// Takes the design `doc_id`, or `only` these objects of it, as it is
    /// now, and puts that on the cut list. A note says how it went.
    pub(super) fn put_on_cut_list(&mut self, doc_id: u64, only: Option<Vec<u64>>) {
        let tab = self.doc_name(doc_id);
        let only = only.map(|ids| ids.into_iter().map(ObjectId).collect());
        let taken = {
            let s = lock(&self.session);
            // The machine Send would take, also when nobody picked one.
            let machine = s.goes_to(doc_id).machine;
            take::snapshot(&s, doc_id, only, machine.as_ref().map(|m| m.0.as_str()))
        };
        match taken {
            Ok(taken) => {
                let taken = taken.in_tab(&tab);
                let name = taken.name().unwrap_or(tab);
                self.ui.jobs.cut.put(taken, name);
            }
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// The design the job `entry` under Recent, called `name`, kept goes on
    /// the cut list.
    pub(super) fn put_job_on_cut_list(&mut self, entry: &str, name: String) {
        let taken = take::recent(&self.config_dir, entry);
        self.ui.jobs.cut.put(taken, name);
    }

    /// "Open Jobs" on the note `toast`: the cut list from its top.
    pub(super) fn open_cut_list(&mut self, toast: u64) {
        self.ui.toasts.retain(|t| t.id != toast);
        self.show_jobs();
        let panels = &mut self.ui.prepare.panels;
        if panels.collapsed(SidePanel::Jobs) {
            panels.set_collapsed(SidePanel::Jobs, false);
        }
        self.ui.jobs.cut.reveal = true;
    }

    /// Shows `note` of a design on the list. The one before goes: its
    /// number is not right any more.
    pub(super) fn note_on_list(&mut self, note: Toast) {
        if note.action == Some(ToastAction::OpenJobs) {
            (self.ui.toasts).retain(|t| t.action != Some(ToastAction::OpenJobs));
        }
        self.toast(note);
    }
}
