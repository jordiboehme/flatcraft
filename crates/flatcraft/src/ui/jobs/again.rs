//! "Run it again" and "Use these settings" of a job that ended: their
//! texts, why they are dimmed and what they do. The job is read and put
//! in the line on a thread of its own, so a click never waits for a disk
//! or a lock; its answer comes by channel with a repaint.
//!
//! "Use these settings instead" on the card of a job whose machine changed
//! ([`crate::ui::start_check`]) does the same as "Use these settings" of
//! the job it repeats, once the waiting job is out of the line.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};

use flatcraft_device::Protocol;
use flatcraft_engine::CommandError;
use flatcraft_engine::jobs::again::{DAMAGED, EXPORT_IS_ONE_FILE};
use flatcraft_engine::jobs::state::{CheckReason, JobState};
use flatcraft_engine::jobs::{FrozenJob, JobId, JobRunner};
use flatcraft_engine::save_file;
use flatcraft_engine::session::Session;

use super::bar::NOTHING_PICKED;
use super::tree::{CanRun, JobRow, LOOKING, RowKey, Source};
use super::{Ask, JobsState, Pick, person_name};
use crate::ui::cut::SEND_REST;
use crate::ui::recipes::PutBack;
use crate::ui::save_file::SAVING_FILE;
use crate::ui::sends::Pending;
use crate::ui::start_check::USE_LATE_WHY;
use crate::ui::toasts::Toast;
use crate::ui::{FlatCraftApp, journal as jn, lock, person_text};

// ---------------------------------------------------------------- texts

/// The button that puts an ended job, or one step of it, in the line again.
pub const RUN_AGAIN: &str = "Run it again";
/// The chevron beside [`RUN_AGAIN`], which opens its menu.
pub const RUN_MENU: &str = "Run it again menu";
/// Its card.
pub const RUN_MENU_CARD: &str =
    "More ways to use this job: as a file for a USB stick, or its design on the cut list.";
/// Why it is dimmed while the job is read.
pub const BUSY: &str = "FlatCraft is reading this job. It is in the line in a moment.";
/// Why it is dimmed while another job is read.
pub const BUSY_OTHER: &str =
    "FlatCraft is still reading another job. Once that one is in the line, you can run this one.";
/// Why it is dimmed for a moment after a job went into the line.
pub const JUST_RUN: &str =
    "Just put in the line. This button is back in a second, so a double click makes one job.";
/// The button that puts a job's settings back on its design.
pub const USE: &str = jn::USE;
/// Its card.
pub const USE_CARD: &str = jn::USE_CARD;
/// Why it is dimmed until the disk said whether the project file is there.
pub const FILE_LOOKING: &str = "FlatCraft is looking for this job's project file.";
/// Why it is dimmed for a job of a design without a project file, which may
/// have been saved later. The Journal's "Use on the open design" needs no
/// file, but as many steps as the job has
/// ([`flatcraft_engine::journal::use_plan`]).
pub const NEVER_SAVED: &str = "This design had no project file when the job was sent, so FlatCraft does not know which file to open. To get its settings back, open a design in Layout that has as many steps as this job. Then go to the Journal, pick the job and press Use on the open design.";
/// Why it is dimmed for a job that was cut together from the cut list.
pub const JOINED: &str = "This job was cut together from your cut list, so there is no single project to open. To get its settings back, open one of its designs in Layout. Then go to the Journal, pick the job and press Use on the open design.";
/// Why it is dimmed when the project file is gone, and what an open of it
/// that finds no file says.
pub const FILE_GONE: &str = "The project file of this job is not there any more. To get its settings back, open a design in Layout that has as many steps as this job. Then go to the Journal, pick the job and press Use on the open design.";
/// [`NEVER_SAVED`] on the card of a job that waits: the Journal does not
/// have that one yet, only the earlier job it repeats.
pub const NEVER_SAVED_INSTEAD: &str = "This design had no project file when the job was sent, so FlatCraft does not know which file to open. To get its settings back, open a design in Layout that has as many steps as the earlier job. Then go to the Journal, pick that job and press Use on the open design. Cancel this one, you do not need it then.";
/// [`JOINED`] on the same card.
pub const JOINED_INSTEAD: &str = "This job was cut together from your cut list, so there is no single project to open. To get its settings back, open one of its designs in Layout. Then go to the Journal, pick the earlier job and press Use on the open design. Cancel this one, you do not need it then.";
/// [`FILE_GONE`] on the same card.
pub const FILE_GONE_INSTEAD: &str = "The project file of this job is not there any more. To get its settings back, open a design in Layout that has as many steps as the earlier job. Then go to the Journal, pick that job and press Use on the open design. Cancel this one, you do not need it then.";
/// Why it is dimmed for a job the log does not have.
pub const NOT_LOGGED: &str = "This job is not in the journal, so FlatCraft has no settings to put back. Send it again from Prepare.";

/// What to do instead of [`RUN_AGAIN`] while [`USE`] beside it works.
pub const USE_WORKS: &str = "Use these settings still works.";
/// The same while a job of the open design holds [`USE`].
pub const USE_LATER: &str = "Use these settings works once the job of its open design is over.";
/// The same while [`USE`] has no project file to open: the Journal puts
/// the settings on an open design with as many steps.
pub const USE_IN_JOURNAL: &str = "To get its settings back, open a design in Layout that has as many steps as this job. Then go to the Journal, pick the job and press Use on the open design.";

/// What a repeat on a roll does not do: its cutter may start behind the last
/// cut by now, and the bytes say nothing of where the roll lies.
pub const ROLL_MOVED_ON: &str = "On a roll it may miss the old lines.";
/// Why, and what to do about it.
const ROLL_MORE: &str =
    "On a roll the plotter can start elsewhere: to go over the lines twice, set more passes.";
/// What the button is for.
const ONE_MORE: &str = "Makes one more of the same; your open design stays as it is.";

/// The card of [`RUN_AGAIN`] for the picked `row`, or for one `step` of it.
pub fn run_card(row: Option<&JobRow>, step: bool) -> String {
    let what = if step { "only this step" } else { "this job" };
    let how = if row.is_some_and(|r| r.saved) {
        "saved"
    } else {
        "sent"
    };
    let puts = format!("Puts {what} in the line again, as it was {how} then.");
    if row.is_some_and(|r| r.writes_file) {
        format!("{puts} It writes a new file and replaces none.\n{ONE_MORE}")
    } else {
        format!(
            "{puts} Nothing moves yet. {ROLL_MOVED_ON}\n{ONE_MORE} The start check comes first. {ROLL_MORE}"
        )
    }
}

/// Queues the job of a log entry, or one step of it, again.
pub type Run =
    Arc<dyn Fn(&Mutex<Session>, &str, Option<usize>) -> Result<JobId, CommandError> + Send + Sync>;
/// Whether a file is there.
pub type There = crate::ui::file_looks::There;

/// Why "Run it again" is dimmed for the pick: the first reason that fits.
pub fn run_why(st: &JobsState) -> Option<String> {
    let Some(row) = st.picked_row() else {
        return Some(NOTHING_PICKED.into());
    };
    let why = match &row.can_run {
        CanRun::No(why) => {
            return Some(match row.key {
                RowKey::Entry(_) => match way_out(st, row) {
                    Some(way) => format!("{why} {way}"),
                    None => why.clone(),
                },
                RowKey::Job(_) => why.clone(),
            });
        }
        CanRun::Looking => LOOKING,
        CanRun::Yes => {
            let step = st.picked.as_ref().and_then(|p| p.step);
            let one_file = step.and_then(|_| one_file_why(row));
            one_file.or(match &st.running_again {
                Some((id, _)) if matches!(&row.key, RowKey::Entry(e) if e == id) => Some(BUSY),
                Some(_) => Some(BUSY_OTHER),
                None => st.rest_until.map(|_| JUST_RUN),
            })?
        }
    };
    Some(why.into())
}

/// Why "Save as file..." is dimmed for the picked `row`: its machine saves
/// none, else its data cannot be used (with what works instead), else a
/// file is on its way.
pub(super) fn save_why(st: &JobsState, row: &JobRow) -> Option<String> {
    let machine = match &row.source {
        Source::Live(job) | Source::Stored(job) => save_file::can_save(job.made_for()).err(),
        Source::Logged => row.writes_file.then_some(save_file::WRITES_FILES),
    };
    if let Some(why) = machine {
        return Some(why.into());
    }
    match &row.can_run {
        CanRun::No(_) => run_why(st),
        CanRun::Looking => Some(LOOKING.into()),
        CanRun::Yes => st.file_busy.then(|| SAVING_FILE.into()),
    }
}

/// What a press on "Save as file..." asks for, like [`ask`].
pub(super) fn ask_to_save(st: &JobsState) -> Option<Ask> {
    let pick = st.picked.as_ref()?;
    let RowKey::Entry(entry) = &pick.key else {
        return None;
    };
    Some(Ask::SaveFile {
        entry: entry.clone(),
        step: pick.step,
    })
}

/// Why one step of `row` cannot run alone: an export writes all of them
/// into one file. The log does not say which job was an export, so a file
/// job of several steps waits until its data is read.
fn one_file_why(row: &JobRow) -> Option<&'static str> {
    if !row.writes_file || row.steps.len() < 2 {
        return None;
    }
    match &row.source {
        Source::Live(job) | Source::Stored(job) => {
            matches!(job.profile.protocol, Protocol::Export { .. }).then_some(EXPORT_IS_ONE_FILE)
        }
        Source::Logged => Some(LOOKING),
    }
}

/// What a press on [`RUN_AGAIN`] asks for: the picked job, or the picked
/// step of it.
pub(super) fn ask(st: &JobsState) -> Option<Ask> {
    let pick = st.picked.as_ref()?;
    let RowKey::Entry(entry) = &pick.key else {
        return None;
    };
    Some(Ask::RunAgain {
        entry: entry.clone(),
        step: pick.step,
    })
}

/// Why [`USE`] is dimmed for the picked `row`, which ended: the first
/// reason that fits.
pub fn use_why(st: &JobsState, row: &JobRow) -> Option<&'static str> {
    match &row.key {
        RowKey::Job(_) => Some(NOT_LOGGED),
        RowKey::Entry(_) if !row.designs.is_empty() => Some(JOINED),
        // The picked job has a [`Held`] while its design is open.
        RowKey::Entry(_) => file_why(st, row.project.as_deref(), st.held.is_some())
            .or_else(|| st.held.as_ref()?.why),
    }
}

/// Why the project `file` of a log entry cannot be opened. A design that
/// is `open` needs no file: its tab comes to the front, as from the
/// Journal.
fn file_why(st: &JobsState, file: Option<&Path>, open: bool) -> Option<&'static str> {
    let Some(file) = file else {
        return Some(NEVER_SAVED);
    };
    if open {
        return None;
    }
    match st.kept.there(file) {
        Some(true) => None,
        Some(false) => Some(FILE_GONE),
        None => Some(FILE_LOOKING),
    }
}

/// What works for the picked `row`, a log entry that cannot run again.
/// `None` until the disk said whether its project file is there.
fn way_out(st: &JobsState, row: &JobRow) -> Option<&'static str> {
    let held = st.held.as_ref().and_then(|h| h.why);
    match use_why(st, row) {
        None => Some(USE_WORKS),
        Some(FILE_LOOKING) => None,
        why if why == held => Some(USE_LATER),
        Some(_) => Some(USE_IN_JOURNAL),
    }
}

/// Whether a job holds the open design of the picked job.
pub(super) struct Held {
    /// The design's document.
    doc_id: u64,
    /// The runner revision this was read at.
    read_at: Option<(usize, u64)>,
    /// The Plan panel's reason ([`FlatCraftApp::doc_job_holds_now`]).
    why: Option<&'static str>,
}

/// "Use these settings instead" of a waiting job that runs again.
pub(crate) struct Instead {
    /// The log entry it repeats.
    of: String,
    /// The project file that entry names.
    project: Option<PathBuf>,
    /// It was cut together from the cut list.
    joined: bool,
    /// Why the button is dimmed, set every frame of Jobs
    /// ([`FlatCraftApp::pump_use_instead`]).
    pub why: Option<&'static str>,
    held: Option<InsteadHeld>,
}

/// What the log and the runner say about it, and what that was read from:
/// neither is asked again while nothing changed.
struct InsteadHeld {
    /// The runner revision, the builds of the rows (a new log builds them
    /// again) and the open document of the project.
    read_at: (Option<(usize, u64)>, u64, Option<u64>),
    why: Option<&'static str>,
}

impl Instead {
    /// For the frozen `job`; `None` when it repeats none.
    pub(crate) fn of(job: &FrozenJob) -> Option<Self> {
        Some(Self {
            of: job.again.as_ref()?.of.clone(),
            project: job.path.clone(),
            joined: job.is_joined(),
            why: Some(FILE_LOOKING),
            held: None,
        })
    }
}

fn damaged() -> CommandError {
    CommandError::Refused(DAMAGED.into())
}

/// The job that is read on a thread of its own.
pub struct Reading {
    answer: Receiver<Result<JobId, CommandError>>,
}

impl FlatCraftApp {
    /// Keeps why the design of the picked job that ended must not change
    /// now ([`Held`]). The runner is asked only when its jobs, the pick or
    /// the open designs changed. Call it after
    /// [`FlatCraftApp::pump_jobs`], never while holding the session lock.
    pub(crate) fn pump_held_design(&mut self) {
        let row = self.ui.jobs.picked_row();
        let file = row.and_then(|r| r.project.clone());
        let Some((doc_id, _)) = file.and_then(|f| self.open_doc_of(&f)) else {
            self.ui.jobs.held = None;
            return;
        };
        let read_at = self.ui.jobs.read_at;
        let held = self.ui.jobs.held.as_ref();
        if held.is_some_and(|h| h.doc_id == doc_id && h.read_at == read_at) {
            return;
        }
        let why = self.doc_job_holds_now(doc_id);
        self.ui.jobs.held = Some(Held {
            doc_id,
            read_at,
            why,
        });
    }

    /// Starts to read the job of `entry` and to queue it again, or only its
    /// `step`, on a thread of its own: the file, the session lock and the
    /// runner never hold the window.
    pub(super) fn run_again(&mut self, ctx: &egui::Context, entry: String, step: Option<usize>) {
        // The second click of a double click, in the same frame or drawn
        // before the job was read.
        if self.ui.jobs.running_again.is_some() || self.ui.jobs.rest_until.is_some() {
            return;
        }
        let (tx, answer) = mpsc::channel();
        let run = Arc::clone(&self.ui.jobs.kept.files.run);
        let session = Arc::clone(&self.session);
        let (of, ctx) = (entry.clone(), ctx.clone());
        let started = std::thread::Builder::new()
            .name("flatcraft-run-again".into())
            .spawn(move || {
                // A crash over a file is a file that cannot be used.
                let answer = catch_unwind(AssertUnwindSafe(|| run(&session, &of, step)));
                let _ = tx.send(answer.unwrap_or_else(|_| Err(damaged())));
                ctx.request_repaint();
            });
        match started {
            Ok(_) => {
                self.ui.jobs.running_again = Some((entry, step));
                self.ui.jobs.reading = Some(Reading { answer });
            }
            Err(e) => self.toast(Toast::error(format!(
                "FlatCraft cannot read this job: {e}."
            ))),
        }
    }

    /// Takes the answer of [`Self::run_again`]: the new job is watched like
    /// a send of the person's, from no document, and picked while the
    /// person did not pick another job or step meanwhile. A refusal is
    /// the engine's text. After a new job the button rests for a moment: a
    /// job that only writes a file can be over before the second click of a
    /// double click. Call it before `pump_sends`, never while holding the
    /// session lock.
    pub(crate) fn pump_run_again(&mut self, ctx: &egui::Context) {
        if let Some(until) = self.ui.jobs.rest_until {
            let left = until.saturating_duration_since((self.clock)());
            if left.is_zero() {
                self.ui.jobs.rest_until = None;
            } else {
                ctx.request_repaint_after(left);
            }
        }
        let Some(reading) = &self.ui.jobs.reading else {
            return;
        };
        let answer = match reading.answer.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(damaged()),
            Ok(answer) => answer,
        };
        self.ui.jobs.reading = None;
        let of = self.ui.jobs.running_again.take();
        match answer {
            Ok(id) => {
                self.sends.watch(Pending {
                    id,
                    doc_id: None,
                    material: None,
                    only: false,
                });
                if let Some((entry, step)) = &of {
                    self.count_again(id, entry, *step);
                }
                let now = (self.clock)();
                self.ui.jobs.rest_until = Some(now + SEND_REST);
                ctx.request_repaint_after(SEND_REST);
                // A person who looks at another job or step by now stays
                // there.
                let picked = self.ui.jobs.picked.as_ref();
                let asked = of.map(|(entry, step)| (RowKey::Entry(entry), step));
                if picked.is_some_and(|p| asked == Some((p.key.clone(), p.step))) {
                    self.pick_job(id);
                    // The job may be over and in the log already: new rows
                    // take the pick to its entry.
                    self.ui.jobs.built = None;
                }
            }
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// The new job `id` repeats the one of `entry`. When that broke off and
    /// gave its pieces back to the cut list, they count for the new job now,
    /// as after "Cut together". One step of several does not cut a piece whole.
    fn count_again(&mut self, id: JobId, entry: &str, step: Option<usize>) {
        let runner = Arc::clone(&lock(&self.session).jobs);
        let jobs = runner.jobs();
        let was = (jobs.iter()).find(|j| j.id != id && j.cut_log_entry.as_deref() == Some(entry));
        let Some(was) = was else {
            return;
        };
        if step.is_some() && was.steps.len() > 1 {
            return;
        }
        let st = &mut self.ui.jobs;
        if st.cut.ticks.sent_again(id, was.id) {
            st.cut.numbers_changed();
            let name = jobs.iter().find(|j| j.id == id).unwrap_or(was);
            st.together.jobs.push((id, name.name.clone()));
        }
    }

    /// Keeps why "Use these settings instead" is dimmed on the cards of jobs
    /// whose machine changed: a part of the job ran, else the reasons of
    /// [`use_why`] for the job it repeats. Call it while Jobs shows, after
    /// [`FlatCraftApp::pump_jobs`], never while holding the session lock.
    pub(in crate::ui) fn pump_use_instead(&mut self, ctx: &egui::Context) {
        for i in 0..self.ui.start_check.cards.len() {
            let card = &mut self.ui.start_check.cards[i];
            if card.check.changed_since.is_empty() {
                continue;
            }
            let ran = card.check.step_index > 0 || card.check.reason == CheckReason::Resume;
            let Some(mut instead) = card.instead.take() else {
                continue;
            };
            instead.why = if ran {
                Some(USE_LATE_WHY)
            } else {
                self.instead_why(&mut instead, ctx)
            };
            self.ui.start_check.cards[i].instead = Some(instead);
        }
    }

    /// Why the job `instead` repeats cannot give its settings now.
    fn instead_why(&mut self, instead: &mut Instead, ctx: &egui::Context) -> Option<&'static str> {
        if let Some(file) = &instead.project {
            // A new card: the file may have moved since the last look, and
            // the job would leave the line for nothing.
            if instead.held.is_none() {
                self.ui.jobs.kept.forget_there(file);
            }
            self.ui.jobs.kept.ask_there(file, ctx);
        }
        let open = instead.project.as_deref().and_then(|f| self.open_doc_of(f));
        let doc_id = open.map(|(doc_id, _)| doc_id);
        let read_at = (self.ui.jobs.read_at, self.ui.jobs.builds, doc_id);
        if instead.held.as_ref().is_none_or(|h| h.read_at != read_at) {
            let logged = lock(&self.session).cut_log().get(&instead.of).is_some();
            let why = if logged {
                doc_id.and_then(|doc_id| self.doc_job_holds_now(doc_id))
            } else {
                Some(NOT_LOGGED)
            };
            instead.held = Some(InsteadHeld { read_at, why });
        }
        let held = instead.held.as_ref().and_then(|h| h.why);
        held.filter(|why| *why == NOT_LOGGED)
            .or_else(|| {
                let why = file_why(&self.ui.jobs, instead.project.as_deref(), doc_id.is_some())?;
                Some(match why {
                    NEVER_SAVED if instead.joined => JOINED_INSTEAD,
                    NEVER_SAVED => NEVER_SAVED_INSTEAD,
                    FILE_GONE => FILE_GONE_INSTEAD,
                    other => other,
                })
            })
            .or(held)
    }

    /// "Use these settings instead" on the card of `job`: takes the job out
    /// of the line, then does what [`Self::use_settings_of`] does for the
    /// job it repeats. What it needs is asked again first, so a job never
    /// leaves the line for nothing. The pick goes back to the job it
    /// repeats. Never call it while holding the session lock.
    pub(in crate::ui) fn use_settings_instead(&mut self, runner: &JobRunner, job: JobId) {
        let card = self.ui.start_check.card(job);
        let Some(instead) = card.and_then(|c| c.instead.as_ref()) else {
            return;
        };
        if instead.why.is_some() {
            return;
        }
        let of = instead.of.clone();
        let log = lock(&self.session).cut_log();
        let Some(e) = log.get(&of) else {
            self.toast(Toast::warning(NOT_LOGGED));
            return;
        };
        if let Some(why) = self.make_again_held(e) {
            self.toast(Toast::warning(why));
            return;
        }
        runner.cancel(job);
        // Started, stopped or gone meanwhile: nothing to replace.
        if runner.get(job).map(|j| j.state) != Some(JobState::Cancelled) {
            return;
        }
        self.sends.forget(job);
        self.ui.start_check.cards.retain(|c| c.job != job);
        if self.ui.jobs.picks(job) {
            self.ui.jobs.picked = Some(Pick::new(RowKey::Entry(of.clone()), None));
        }
        self.use_settings_of(&of);
    }

    /// "Use these settings" of the job of `entry`: opens its project file
    /// and puts its settings on it, as the Journal's button does.
    pub(super) fn use_settings_of(&mut self, entry: &str) {
        let log = lock(&self.session).cut_log();
        if let Some(e) = log.get(entry).cloned() {
            let name = person_name(&e.document, e.path.is_some());
            self.make_again(e, PutBack::settings(&name));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use flatcraft_device::link::fake::FakeFinder;
    use flatcraft_device::{PlotterProfile, ProfileStore, Transport, TransportError};
    use flatcraft_engine::jobs::TransportFactory;
    use flatcraft_engine::jobs::runner::{DeviceTransports, OutputFolder};
    use flatcraft_engine::jobs::state::Check;
    use flatcraft_engine::machines::{Machine, MachineId, Machines, SEED_PROFILE};
    use flatcraft_engine::prefs::Preferences;
    use flatcraft_engine::session::Origin;
    use flatcraft_engine::unlocked;
    use serde_json::json;

    use super::*;
    use crate::ui::Workspace;
    use crate::ui::recall::WAITING_LINE_WHY;

    /// The second click of a double click can come from a frame drawn
    /// before the job was read, where the button is not dimmed yet.
    #[test]
    fn a_second_call_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let session = Session::with_finder(
            ProfileStore::load(&dir.path().join("profiles")).unwrap(),
            Preferences::default(),
            true,
            dir.path().into(),
            Arc::new(FakeFinder::new(Vec::new())),
        );
        let ctx = egui::Context::default();
        let now = Instant::now();
        let session = Arc::new(Mutex::new(session));
        let mut app = FlatCraftApp::new(&ctx, session, dir.path().into()).with_clock(move || now);
        let asked = Arc::new(AtomicUsize::new(0));
        let (count, (go, gate)) = (Arc::clone(&asked), mpsc::channel::<()>());
        let gate = Mutex::new(gate);
        app.ui.jobs.kept.files.run = Arc::new(move |_, _, _| {
            count.fetch_add(1, Ordering::SeqCst);
            let _ = gate.lock().unwrap().recv();
            Ok(JobId(1))
        });
        app.run_again(&ctx, "first".into(), None);
        app.run_again(&ctx, "second".into(), Some(1));
        assert_eq!(app.ui.jobs.running_again, Some(("first".into(), None)));
        // Two answers wait, so a second read would end as well.
        go.send(()).unwrap();
        go.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while app.ui.jobs.running_again.is_some() {
            assert!(Instant::now() < deadline, "no answer");
            std::thread::sleep(Duration::from_millis(1));
            app.pump_run_again(&ctx);
        }
        // Read, and in the line: the button rests, and so does the call.
        app.run_again(&ctx, "third".into(), None);
        assert_eq!(app.ui.jobs.running_again, None);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    const RECT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="40" height="30"/></svg>"#;

    /// File Output, whose preset now has its grid some mm further right.
    struct Moved(Arc<Mutex<f64>>);

    impl TransportFactory for Moved {
        fn open(
            &self,
            machine: &Machine,
            profile: &PlotterProfile,
            folder: Option<OutputFolder>,
            estimate_s: f64,
        ) -> Result<Box<dyn Transport + Send>, TransportError> {
            DeviceTransports.open(machine, profile, folder, estimate_s)
        }

        fn profile_now(&self, _machine: &MachineId) -> Option<PlotterProfile> {
            let mut p = ProfileStore::system().plotter(SEED_PROFILE).ok()?;
            for m in &mut p.media {
                m.grid.origin_x_mm += *self.0.lock().unwrap();
            }
            Some(p)
        }
    }

    /// The card of a job that repeats another on a changed machine, as the
    /// last frame left it: what happens now, the window does not know yet.
    struct Repeat {
        _dir: tempfile::TempDir,
        app: FlatCraftApp,
        runner: Arc<JobRunner>,
        shift: Arc<Mutex<f64>>,
        id: JobId,
    }

    impl Repeat {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let output = dir.path().join("output");
            std::fs::create_dir_all(&output).unwrap();
            let machines = Machines::seeded(Some(output));
            machines.save(dir.path()).unwrap();
            let mut session = Session::with_finder(
                ProfileStore::load(&dir.path().join("profiles")).unwrap(),
                Preferences::default(),
                true,
                dir.path().into(),
                Arc::new(FakeFinder::new(Vec::new())),
            );
            let shift = Arc::new(Mutex::new(0.0));
            session.use_transports(Box::new(Moved(Arc::clone(&shift))));
            let runner = Arc::clone(&session.jobs);
            for (command, params) in [
                ("object.import_svg", json!({ "name": "rect", "svg": RECT })),
                (
                    "project.save",
                    json!({ "path": dir.path().join("Rect.flatcraft") }),
                ),
            ] {
                session.execute(command, params, Origin::User).unwrap();
            }
            let ctx = egui::Context::default();
            let now = Instant::now();
            let session = Arc::new(Mutex::new(session));
            let app = FlatCraftApp::new(&ctx, session, dir.path().into()).with_clock(move || now);
            let mut r = Self {
                _dir: dir,
                app,
                runner,
                shift,
                id: JobId(0),
            };
            let first = r.send();
            let entry = r.wait("the first job", || {
                let j = r.runner.get(first).unwrap();
                (j.state == JobState::Done).then_some(j.cut_log_entry)?
            });
            *r.shift.lock().unwrap() = 1.5;
            r.id = unlocked::run_again(&r.app.session, &entry, None).unwrap();
            r.wait("the check", || r.check());
            r.app.ui.workspace = Workspace::Jobs;
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                r.app.pump_jobs();
                r.app.pump_kept_jobs(&ctx);
                r.app.pump_start_checks(&ctx);
                r.app.pump_use_instead(&ctx);
                let card = r.app.ui.start_check.card(r.id).unwrap();
                if card.instead.as_ref().unwrap().why.is_none() {
                    return r;
                }
                assert!(Instant::now() < deadline, "the button stays dimmed");
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        /// The person's send of the open design to File Output.
        fn send(&self) -> JobId {
            let machine = lock(&self.app.session).machines.list[0].id.clone();
            let params = json!({ "machine_id": machine.0 });
            let r = unlocked::execute(&self.app.session, "job.send", params, Origin::User);
            JobId(r.unwrap()["job_id"].as_u64().unwrap())
        }

        /// The check the repeated job waits at.
        fn check(&self) -> Option<Check> {
            match self.runner.get(self.id)?.state {
                JobState::Waiting(c) => Some(c),
                _ => None,
            }
        }

        fn wait<T>(&self, what: &str, f: impl Fn() -> Option<T>) -> T {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                if let Some(t) = f() {
                    return t;
                }
                assert!(Instant::now() < deadline, "{what}");
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn toasts(&self) -> Vec<&str> {
            let toasts = self.app.ui.toasts.iter();
            toasts.map(|t| t.text.as_str()).collect()
        }
    }

    /// Since the frame that drew the button a job of the design got in the
    /// line, or the repeated job started: the design stays as it is, and
    /// the repeated job stays where it is.
    #[test]
    fn the_other_way_looks_again_at_the_click() {
        let mut wrong = Vec::new();
        for what in ["a job of the design waits", "it started"] {
            let mut r = Repeat::new();
            let c = r.check().unwrap();
            let said = if what == "it started" {
                let runner = &r.runner;
                runner
                    .start_as_then(r.id, c.number, 0, &c.reason, &c.changed_since, Origin::User)
                    .unwrap();
                r.wait("it is done", || {
                    (r.runner.get(r.id)?.state == JobState::Done).then_some(())
                });
                vec![]
            } else {
                // Behind the repeated one, on the same machine.
                let other = r.send();
                r.wait("the design's own job", || {
                    (r.runner.get(other)?.state == JobState::Queued).then_some(())
                });
                vec![WAITING_LINE_WHY]
            };
            let before = r.runner.get(r.id).unwrap().state;
            r.app.ui.toasts.clear();
            let runner = Arc::clone(&r.runner);
            r.app.use_settings_instead(&runner, r.id);
            let after = r.runner.get(r.id).unwrap().state;
            if after != before {
                wrong.push(format!("{what}: {after:?}"));
            }
            if r.toasts() != said {
                wrong.push(format!("{what}: it says {:?}", r.toasts()));
            }
            if r.app.ui.workspace != Workspace::Jobs {
                wrong.push(format!("{what}: the design opened"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The card says what was seen, so a start with the lines of before
    /// starts nothing: the runner compares them with its own.
    #[test]
    fn a_start_with_the_lines_of_before_starts_nothing() {
        let mut r = Repeat::new();
        let seen = r.check().unwrap();
        *r.shift.lock().unwrap() = 2.5;
        let go = |r: &Repeat| {
            r.runner.start_as_then(
                r.id,
                seen.number,
                0,
                &seen.reason,
                &seen.changed_since,
                Origin::User,
            )
        };
        go(&r).unwrap();
        let now = r.wait("the new lines", || {
            r.check().filter(|c| c.changed_since != seen.changed_since)
        });
        let runner = Arc::clone(&r.runner);
        let card = |r: &Repeat| r.app.ui.start_check.card(r.id).unwrap().check.clone();
        assert_eq!(card(&r).changed_since, seen.changed_since);
        r.app.start_job(
            &runner,
            r.id,
            (seen.number, 0),
            &seen.reason,
            &seen.changed_since,
        );
        assert_eq!(r.check(), Some(now.clone()));
        assert_eq!(card(&r).changed_since, now.changed_since);
        assert!(r.toasts().is_empty(), "{:?}", r.toasts());
        // The lines the person read now start it.
        r.app.start_job(
            &runner,
            r.id,
            (now.number, 0),
            &now.reason,
            &now.changed_since,
        );
        r.wait("it is done", || {
            (r.runner.get(r.id)?.state == JobState::Done).then_some(())
        });
    }
}
