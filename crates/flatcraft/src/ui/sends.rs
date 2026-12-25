//! The window's sends on their way: every Send queues its job on the
//! runner and returns at once
//! (`flatcraft_engine::unlocked::queue_window_send`); a job whose plan
//! was no longer the document's is queued as Preparing and planned
//! there. The window never waits on the runner. It takes the reply of
//! each job when it has found its place (the toast, the "How did it go?"
//! question, the test cut card): a file job when it is written, waits
//! for a folder or is queued behind a job that waits for the person; a
//! knife job when it is queued or waits for its start check.
//!
//! The runner tells the window about every change of a job with a repaint
//! ([`Sends::listen`]), so the window shows jobs as they move without
//! polling.
//!
//! A file job that waits for a folder (its machine always asks, has no
//! folder yet, or its folder is gone) is answered here. The person's own
//! job opens the folder picker at once; an agent's job never pops a
//! dialog on its own: a toast offers "Pick a folder". One picker at a
//! time, so several waiting jobs are asked one after another. The pick
//! goes to the runner ([`JobRunner::set_folder`]), which keeps it on a
//! machine that remembers its folder; Cancel in the picker cancels the
//! job. FlatCraft never makes a folder: the person makes one in the
//! picker.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use flatcraft_engine::CommandError;
use flatcraft_engine::jobs::send::{Sent, finished_reply, prepared_reply};
use flatcraft_engine::jobs::state::{CheckReason, JobState, JobView};
use flatcraft_engine::jobs::{JobId, JobRunner};
use flatcraft_engine::session::Origin;

use super::files::FileRequest;
use super::toasts::{Toast, ToastAction};

/// The toast after the picker was cancelled.
pub const PICK_CANCELLED: &str = "No folder, no file: the job was cancelled.";

/// The toast of an agent's job that waits for a folder.
pub fn agent_waits(machine: &str) -> String {
    format!("An agent's job for {machine} waits for a folder.")
}

/// The toast after a pick for a machine whose folder is gone.
pub fn folder_gone(folder: &Path) -> String {
    format!(
        "The folder {} is gone, so FlatCraft asked where to save.",
        folder.display()
    )
}

/// The title of the folder picker for the job `job` of `machine`.
pub fn picker_title(job: &str, machine: &str) -> String {
    format!("Pick a folder for {job} ({machine})")
}

/// Where the folder picker starts: the machine's folder if it is there,
/// else its parent if that is there, else the Documents folder (`None`:
/// the system's choice).
pub fn start_dir(folder: Option<&Path>, documents: Option<&Path>) -> Option<PathBuf> {
    folder
        .into_iter()
        .flat_map(|f| [Some(f), f.parent()])
        .flatten()
        .find(|d| d.is_dir())
        .or(documents)
        .map(Path::to_path_buf)
}

/// True for a job that waits for the person to pick a folder.
fn waits_for_folder(state: &JobState) -> bool {
    matches!(state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
}

/// A send of the window that the runner prepares.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub id: JobId,
    /// The document it was sent from; `None` for a job run again, which
    /// touches none.
    pub doc_id: Option<u64>,
    /// The document's material at the click: its test cut card folds
    /// when the send went through.
    pub material: Option<String>,
    /// The window sent it with Send selected only (a one-off send of part
    /// of the design).
    pub only: bool,
}

/// The sends that wait for their reply, and the runner the window
/// listens to.
#[derive(Default)]
pub struct Sends {
    pending: Vec<Pending>,
    listening: Option<Weak<JobRunner>>,
    /// Sends whose job waits for a folder: watched again after the pick.
    parked: Vec<Pending>,
    /// Jobs whose folder was picked. Until the runner moves them on they
    /// still wait for a folder; that is no reply and no new question.
    picked: HashSet<JobId>,
    /// The jobs waiting for a folder that were seen: asked, queued for
    /// the picker, or offered in a toast.
    seen: HashSet<JobId>,
    /// The person's jobs to ask a folder for, one picker at a time.
    asks: VecDeque<JobId>,
    /// The runner's revision at the last look for folder waits.
    scanned: Option<u64>,
    /// Sends whose job was queued behind another job: their reply came
    /// at once ("queued"), and the toast, the last sent job and the
    /// outcome question follow when the job is done.
    later: Vec<Pending>,
    /// The window's one-off sends ([`Pending::only`]) while their job is
    /// active: their start check knows them after the reply came.
    one_offs: HashSet<JobId>,
}

/// What a look at the runner found (see [`Sends::scan`]).
#[derive(Debug, Default)]
pub struct Scan {
    /// The jobs that wait for a folder now.
    pub waiting: HashSet<JobId>,
    /// Agents' jobs that started to wait for a folder.
    pub agents: Vec<JobView>,
}

impl std::fmt::Debug for Sends {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sends")
            .field("pending", &self.pending)
            .field("parked", &self.parked)
            .field("asks", &self.asks)
            .field("later", &self.later)
            .finish_non_exhaustive()
    }
}

impl Sends {
    /// Waits for the reply of `pending`.
    pub fn watch(&mut self, pending: Pending) {
        if pending.only {
            self.one_offs.insert(pending.id);
        }
        self.pending.push(pending);
    }

    /// True for a job the window sent with Send selected only, while it is
    /// active.
    pub fn one_off(&self, id: JobId) -> bool {
        self.one_offs.contains(&id)
    }

    /// True while a send waits for its reply.
    pub fn busy(&self) -> bool {
        !self.pending.is_empty()
    }

    /// True while a send of the document `doc_id` waits for its reply.
    pub fn sending(&self, doc_id: u64) -> bool {
        self.pending.iter().any(|p| p.doc_id == Some(doc_id))
    }

    /// Asks `ctx` for a frame at every change of a job of `runner`. Only
    /// a repaint: a listener runs on the runner's threads and must never
    /// take the session lock. A new runner (tests swap it) gets its own.
    pub fn listen(&mut self, runner: &Arc<JobRunner>, ctx: &egui::Context) {
        let current = self
            .listening
            .as_ref()
            .is_some_and(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(runner)));
        if current {
            return;
        }
        let ctx = ctx.clone();
        runner.on_change(Box::new(move || ctx.request_repaint()));
        self.listening = Some(Arc::downgrade(runner));
        self.scanned = None;
    }

    /// The sends whose reply is there, with it. Never call it while
    /// holding the session lock.
    pub fn take_ready(&mut self, runner: &JobRunner) -> Vec<(Pending, Result<Sent, CommandError>)> {
        let mut ready = Vec::new();
        let picked = &mut self.picked;
        self.pending.retain(|p| {
            if picked.contains(&p.id)
                && runner.get(p.id).is_some_and(|v| waits_for_folder(&v.state))
            {
                return true;
            }
            match prepared_reply(runner, p.id, p.doc_id) {
                Some(reply) => {
                    picked.remove(&p.id);
                    ready.push((p.clone(), reply));
                    false
                }
                None => true,
            }
        });
        ready
    }

    /// Keeps `pending`, whose job was queued behind another job, until it
    /// ends: [`Sends::take_finished`] hands it back then.
    pub fn later(&mut self, pending: Pending) {
        self.later.push(pending);
    }

    /// The queued sends whose job ended done or failed, with their
    /// reply (the error of a failed job). A job that was stopped or
    /// cancelled is dropped without a reply. Never call it while holding
    /// the session lock.
    pub fn take_finished(
        &mut self,
        runner: &JobRunner,
    ) -> Vec<(Pending, Result<Sent, CommandError>)> {
        let mut out = Vec::new();
        self.later.retain(|p| {
            let Some(view) = runner.get(p.id) else {
                return false;
            };
            match view.state {
                JobState::Done | JobState::Failed(_) => {
                    if let Some(reply) = finished_reply(runner, p.id, p.doc_id) {
                        out.push((p.clone(), reply));
                    }
                    false
                }
                ref s => s.is_active(),
            }
        });
        out
    }

    /// Keeps `pending`, whose job waits for a folder, until one is picked.
    pub fn park(&mut self, pending: Pending) {
        self.parked.push(pending);
    }

    /// A folder was picked for job `id`: its send is watched again, so
    /// its reply comes when the file is written.
    pub fn resume(&mut self, id: JobId) {
        self.picked.insert(id);
        let (back, keep): (Vec<_>, Vec<_>) = self.parked.drain(..).partition(|p| p.id == id);
        self.parked = keep;
        self.pending.extend(back);
    }

    /// Stops watching job `id` (cancelled on purpose): no reply and no
    /// toast come for it.
    pub fn forget(&mut self, id: JobId) {
        self.pending.retain(|p| p.id != id);
        self.parked.retain(|p| p.id != id);
        self.later.retain(|p| p.id != id);
        self.picked.remove(&id);
        self.one_offs.remove(&id);
    }

    /// Asks for a folder for job `id` next (a toast's "Pick a folder").
    pub fn ask_first(&mut self, id: JobId) {
        self.asks.retain(|a| *a != id);
        self.asks.push_front(id);
    }

    /// The next job to ask a folder for, if any.
    pub fn next_ask(&mut self) -> Option<JobId> {
        self.asks.pop_front()
    }

    /// Looks for jobs that wait for a folder, when a job changed since
    /// the last look (`None` otherwise). The person's new ones are queued
    /// for the picker; agents' new ones are returned for a toast. Never
    /// call it while holding the session lock.
    pub fn scan(&mut self, runner: &JobRunner) -> Option<Scan> {
        let revision = runner.revision();
        if self.scanned == Some(revision) {
            return None;
        }
        self.scanned = Some(revision);
        // A one-off whose job ended is no one-off any more.
        self.one_offs
            .retain(|id| runner.get(*id).is_some_and(|v| v.state.is_active()));
        let waits: Vec<JobView> = runner
            .jobs()
            .into_iter()
            .filter(|j| waits_for_folder(&j.state))
            .collect();
        let waiting: HashSet<JobId> = waits.iter().map(|j| j.id).collect();
        self.seen.retain(|id| waiting.contains(id));
        // A send whose job ended another way (stopped, or cancelled by an
        // agent) waits for nothing any more.
        self.parked.retain(|p| waiting.contains(&p.id));
        self.picked
            .retain(|id| waiting.contains(id) || self.pending.iter().any(|p| p.id == *id));
        let mut agents = Vec::new();
        for job in waits {
            if self.picked.contains(&job.id) || !self.seen.insert(job.id) {
                continue;
            }
            match job.origin {
                Origin::User => self.asks.push_back(job.id),
                Origin::Agent => agents.push(job),
            }
        }
        Some(Scan { waiting, agents })
    }
}

impl super::FlatCraftApp {
    /// Answers the jobs that wait for a folder (see the module docs):
    /// toasts for agents' jobs, and the picker for the next job to ask.
    /// Never call it while holding the session lock.
    pub(crate) fn pump_folder_waits(&mut self, ctx: &egui::Context, runner: &Arc<JobRunner>) {
        if let Some(scan) = self.sends.scan(runner) {
            // A job that no longer waits (an agent cancelled it) takes
            // its toast with it.
            self.ui.toasts.retain(|t| match &t.action {
                Some(ToastAction::PickFolder(id)) => scan.waiting.contains(id),
                _ => true,
            });
            for job in scan.agents {
                self.toast(
                    Toast::info(agent_waits(&job.machine_name))
                        .with_action(ToastAction::PickFolder(job.id)),
                );
            }
        }
        // The picker is a dialog too: one at a time. The job keeps its
        // place and is asked about once the open dialog closes.
        if super::modal_open(self) {
            return;
        }
        if let Some(id) = self.sends.next_ask() {
            self.ask_folder(runner, id);
            // The next one in the following frame.
            ctx.request_repaint();
        }
    }

    /// Opens the folder picker for job `id`, if it still waits for one.
    fn ask_folder(&mut self, runner: &JobRunner, id: JobId) {
        let Some(view) = runner.get(id).filter(|v| waits_for_folder(&v.state)) else {
            return;
        };
        if self.sends.picked.contains(&id) {
            return;
        }
        // The machine's folder as the runner sees it now, not as it was at
        // the click: the folder it found gone is the one to name.
        let folder = runner.frozen(id).and_then(|j| runner.folder_now(&j));
        // Gone the same way the runner sees it.
        let gone = folder
            .clone()
            .filter(|f| flatcraft_engine::machines::folder_gone(f));
        let req = FileRequest {
            title: picker_title(&view.name, &view.machine_name),
            directory: start_dir(folder.as_deref(), self.documents_dir.as_deref()),
            ..FileRequest::default()
        };
        self.ui
            .toasts
            .retain(|t| t.action != Some(ToastAction::PickFolder(id)));
        match self.files.pick_folder(&req) {
            Some(dir) => match runner.set_folder(id, dir, Origin::User) {
                Ok(()) => {
                    self.sends.resume(id);
                    self.reload_machines();
                    if let Some(gone) = gone {
                        self.toast(Toast::info(folder_gone(&gone)));
                    }
                }
                // Not asked again on its own: the toast's button asks.
                Err(e) => self.toast(
                    Toast::error(super::person_text(&e)).with_action(ToastAction::PickFolder(id)),
                ),
            },
            None => {
                runner.cancel(id);
                self.sends.forget(id);
                self.toast(Toast::info(PICK_CANCELLED));
            }
        }
    }

    /// Reads `machines.toml` again into the session: the runner may have
    /// kept a picked folder or a last use there, which the Prepare bar, the
    /// Machines panel and the next send must see. Read under the session
    /// lock, so a change a command makes there meanwhile (an agent's
    /// `machines.set_folder`, which writes the file and the session under
    /// that lock) is never overwritten by an older read.
    pub(crate) fn reload_machines(&mut self) {
        let mut s = super::lock(&self.session);
        let dir = s.config_dir.clone();
        match flatcraft_engine::machines::Machines::read(&dir) {
            Ok(m) => s.take_machines(m),
            Err(e) => eprintln!("warning: {e}"),
        }
    }
}
