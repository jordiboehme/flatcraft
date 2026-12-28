//! What the disk says about the jobs of Recent: whether the data of each
//! entry is there ([`stored::look`]), the head of its design for the cut
//! list ([`stored::design_head`]), and the whole job of the picked one
//! ([`engine_again::read`]) for the preview, with its picture and its
//! material colour fills.
//!
//! All of it happens on a thread of its own, one at a time: a disk that
//! hangs holds that thread and nothing else. The answer comes by channel
//! with a repaint. Nothing is asked again while nothing changed: the look
//! only when the cut log changed, a job ended or Jobs is shown again, the
//! read only when the pick changed. The one exception is a job that just
//! ended and has no data: its line is in the log before its data is on
//! disk, so it is looked at a few times more ([`LOOKS_AGAIN`]).
//!
//! Whether the project file of the picked job is there is asked on a
//! thread too, one for each file.
//!
//! The fills of a repeated job the runner still holds come from such a
//! file too. They are made on a thread as well, one that no disk holds.
//!
//! Anybody can edit the files, so what the window draws of them is made
//! or measured here first ([`preview::material_fills`],
//! [`preview::no_plan_reason`]).

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use flatcraft_core::document::Mirror;
use flatcraft_engine::cut_list::Entry;
use flatcraft_engine::cutlog::{CutEntry, CutLog};
use flatcraft_engine::jobs::stored::{self, NoDesign, StoredJob, Unusable};
use flatcraft_engine::jobs::{FrozenJob, again as engine_again};
use flatcraft_engine::unlocked;

use super::tree::{JobRow, RowKey, Source, Thumb};
use super::{FlatCraftApp, again, preview};
use crate::ui::canvas::MaterialFill;
use crate::ui::file_looks::FileLooks;
use crate::ui::job_picture::{Decoded, Shows, decode};
use crate::ui::{Workspace, lock};

/// Whether the data of an entry (by its id, in the config dir) is there.
pub type Look = Arc<dyn Fn(&Path, &str) -> Result<(), Unusable> + Send + Sync>;
/// The whole job of an entry.
pub type ReadJob = Arc<dyn Fn(&Path, &str) -> Result<StoredJob, Unusable> + Send + Sync>;

/// The head of the design of an entry, for the cut list.
pub type DesignHead = Arc<dyn Fn(&Path, &CutEntry) -> Result<Entry, NoDesign> + Send + Sync>;
/// The heads of the designs of entries, by their ids.
type Designs = HashMap<String, Result<Arc<Entry>, NoDesign>>;

/// The material colour fills of a job, by step.
type StepFills = Vec<Vec<MaterialFill>>;
/// Makes the fills of a job from a file.
pub type MakeFills = Arc<dyn Fn(&FrozenJob) -> StepFills + Send + Sync>;

/// How the files are read and what comes of them; tests replace it.
#[derive(Clone)]
pub struct Files {
    pub look: Look,
    pub design: DesignHead,
    pub read: ReadJob,
    pub fills: MakeFills,
    /// Whether a job's project file is there.
    pub there: again::There,
    /// "Run it again".
    pub run: again::Run,
    /// How long after a look that found no data of a job that just ended
    /// the next one comes.
    pub again_after: Duration,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            look: Arc::new(stored::look),
            design: Arc::new(stored::design_head),
            read: Arc::new(engine_again::read),
            fills: Arc::new(preview::fills_by_step),
            there: Arc::new(|file| file.exists()),
            run: Arc::new(unlocked::run_again),
            again_after: Duration::from_secs(2),
        }
    }
}

/// The job of the picked entry as the disk has it.
pub(super) struct Picked {
    id: String,
    /// `None` when there is no job to read: the picture is all there is.
    job: Option<Arc<FrozenJob>>,
    /// The material colour fills of each step of `job`.
    pub fills: StepFills,
    /// The picture, when `job` has no plan to draw.
    pub picture: Option<Arc<Decoded>>,
    /// Why there is no `job`.
    pub unusable: Option<Unusable>,
}

/// How many seconds after its end a job without data may still be about
/// to get it.
const JUST_ENDED_S: u64 = 20;
/// How often such a job is looked at again at most.
const LOOKS_AGAIN: u32 = 10;

/// The fills of a job of this run, by step.
type JobFills = (Arc<FrozenJob>, StepFills);

/// What to do on the thread.
enum Task {
    /// Entries, and the log that has them.
    Look(Vec<String>, Arc<CutLog>),
    /// The entry, and the file of its picture in the log.
    Read(String, Option<PathBuf>),
}

enum Answer {
    Looked(HashMap<String, Result<(), Unusable>>, Designs),
    Read(Picked, Result<(), Unusable>),
}

/// What a look was made for.
struct LookedAt {
    /// Held, so another log never has its address.
    log: Arc<CutLog>,
    finished: HashSet<RowKey>,
    /// Each with when it ended, in seconds since 1970.
    entries: Vec<(String, i64)>,
}

/// The answers of the disk and the thread that asks it.
#[derive(Default)]
pub struct Kept {
    pub files: Files,
    /// The answer for each entry looked at.
    pub(super) looks: HashMap<String, Result<(), Unusable>>,
    /// The design of each entry looked at, or why it has none.
    pub(super) designs: Designs,
    /// Goes up with every change of `designs`.
    pub(super) heads: u64,
    /// The person's answers how to mirror designs of Recent. The job keeps
    /// what it was cut with, so they count until FlatCraft closes.
    mirrors: HashMap<String, Mirror>,
    /// The entries a read found unusable though a look finds nothing: it
    /// reads only the head of the file. Until a read says otherwise.
    found: HashMap<String, Unusable>,
    pub(super) picked: Option<Picked>,
    /// The entry whose read runs or was asked for last.
    asked: Option<String>,
    looked_at: Option<LookedAt>,
    /// The entries that just ended and have no data yet.
    waiting: HashSet<String>,
    /// The ones that have data but no design yet: it is written after it.
    design_due: HashSet<String>,
    /// When they are looked at again.
    due: Option<Instant>,
    /// How often each was looked at for that.
    tries: HashMap<String, u32>,
    /// The fills of the picked job of this run, when it came from a file.
    made: Option<JobFills>,
    making: Option<(Arc<FrozenJob>, Receiver<StepFills>)>,
    /// The build of the rows `looked_at` was compared with last.
    build: Option<u64>,
    running: Option<Receiver<Answer>>,
    /// The project files asked for this visit.
    projects: FileLooks,
    /// Goes up with every answer that changes a row.
    pub(super) answers: u64,
}

impl Kept {
    /// True while a thread is at work.
    pub fn looking(&self) -> bool {
        self.running.is_some() || self.making.is_some() || self.projects.looking()
    }

    /// Whether the project `file` is there; `None` until the disk said so.
    pub(super) fn there(&self, file: &Path) -> Option<bool> {
        self.projects.there(file)
    }

    /// Takes what the disk said about the project files and asks for
    /// `file`, the picked job's, once per visit. While Jobs does not show
    /// (`shown`), only the ones that still look are kept: they are not
    /// asked twice.
    fn look_for(&mut self, file: Option<&Path>, shown: bool, ctx: &egui::Context) {
        self.projects.take();
        if !shown {
            self.projects.forget_all();
            return;
        }
        if let Some(file) = file {
            self.ask_there(file, ctx);
        }
    }

    /// Drops the answer about the project `file`, so it is asked again. A
    /// look that still runs stays: a disk that hangs gets no second one.
    pub(super) fn forget_there(&mut self, file: &Path) {
        self.projects.forget(file);
    }

    /// Asks once per visit whether the project `file` is there
    /// ([`Self::there`]).
    pub(super) fn ask_there(&mut self, file: &Path, ctx: &egui::Context) {
        self.projects.ask(file, &self.files.there, ctx);
    }

    /// The fills made for `job`, by step.
    pub(super) fn fills_of(&self, job: &Arc<FrozenJob>) -> Option<&[Vec<MaterialFill>]> {
        let read = self.picked.as_ref();
        let read = read.and_then(|p| Some((p.job.as_ref()?, &p.fills)));
        let made = self.made.as_ref().map(|(j, fills)| (j, fills));
        let of = read.into_iter().chain(made);
        of.into_iter()
            .find(|(j, _)| Arc::ptr_eq(j, job))
            .map(|(_, fills)| &fills[..])
    }

    /// Keeps the fills of `job`, the picked job of this run that came from
    /// a file: takes them from the thread, or starts one. One at a time.
    fn make_fills(&mut self, job: Option<&Arc<FrozenJob>>, ctx: &egui::Context) {
        if let Some((of, making)) = &self.making {
            let fills = match making.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Vec::new(),
                Ok(fills) => fills,
            };
            self.made = Some((Arc::clone(of), fills));
            self.making = None;
        }
        let Some(job) = job else {
            self.made = None;
            return;
        };
        if self.made.as_ref().is_some_and(|(j, _)| Arc::ptr_eq(j, job)) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (make, of, ctx) = (Arc::clone(&self.files.fills), Arc::clone(job), ctx.clone());
        let started = std::thread::Builder::new()
            .name("flatcraft-job-fills".into())
            .spawn(move || {
                // A crash leaves the job without fills.
                let fills = catch_unwind(AssertUnwindSafe(|| make(&of)));
                let _ = tx.send(fills.unwrap_or_default());
                ctx.request_repaint();
            });
        (self.made, self.making) = match started {
            Ok(_) => (None, Some((Arc::clone(job), rx))),
            Err(_) => (Some((Arc::clone(job), Vec::new())), None),
        };
    }

    /// Takes what a look said at `now`; true when a row changes.
    fn take_looks(
        &mut self,
        looks: HashMap<String, Result<(), Unusable>>,
        mut designs: Designs,
        now: i64,
    ) -> bool {
        let mut changed = false;
        // The ones whose data may still come.
        let entries = self.looked_at.iter().flat_map(|l| &l.entries);
        let just_ended: HashSet<String> = entries
            .filter(|(_, at)| at.abs_diff(now) <= JUST_ENDED_S)
            .map(|(id, _)| id.clone())
            .collect();
        for (id, mut look) in looks {
            let tried = self.tries.get(&id).copied().unwrap_or(0);
            let may_come = just_ended.contains(&id) && tried < LOOKS_AGAIN;
            if look == Err(Unusable::Missing) && may_come {
                self.tries.insert(id.clone(), tried + 1);
                changed |= self.looks.remove(&id).is_some();
                designs.remove(&id);
                self.waiting.insert(id);
                continue;
            }
            self.waiting.remove(&id);
            self.design_due.remove(&id);
            if matches!(designs.get(&id), Some(Err(NoDesign::Missing))) && may_come {
                self.tries.insert(id.clone(), tried + 1);
                designs.remove(&id);
                self.design_due.insert(id.clone());
            }
            if look.is_ok() {
                if let Some(why) = self.found.get(&id) {
                    look = Err(*why);
                }
                // Its data came after the read: read it now.
                let gone = |p: &Picked| p.id == id && p.unusable == Some(Unusable::Missing);
                if self.picked.as_ref().is_some_and(gone) {
                    self.picked = None;
                    self.asked = None;
                }
            }
            changed |= self.looks.get(&id) != Some(&look);
            self.looks.insert(id, look);
        }
        for (id, mut design) in designs {
            if let (Ok(head), Some(mirror)) = (&mut design, self.mirrors.get(&id)) {
                Arc::make_mut(head).answer_mirror(*mirror);
            }
            if self.designs.get(&id) != Some(&design) {
                self.designs.insert(id, design);
                self.heads += 1;
            }
        }
        let again = !self.waiting.is_empty() || !self.design_due.is_empty();
        self.due = again.then(|| Instant::now() + self.files.again_after);
        changed
    }

    /// The person said how to mirror the designs of the entries `ids`.
    pub(super) fn answer_mirror(&mut self, ids: Vec<String>, mirror: Mirror) {
        for id in ids {
            if let Some(Ok(head)) = self.designs.get_mut(&id) {
                Arc::make_mut(head).answer_mirror(mirror);
                self.heads += 1;
            }
            self.mirrors.insert(id, mirror);
        }
    }

    /// The job of the picked entry, once it is read.
    pub(super) fn stored(&self) -> Option<(&str, &Arc<FrozenJob>)> {
        let p = self.picked.as_ref()?;
        Some((&p.id, p.job.as_ref()?))
    }

    /// What was read for the entry `id`; `None` until it is.
    pub(super) fn read_of(&self, id: &str) -> Option<&Picked> {
        self.picked.as_ref().filter(|p| p.id == id)
    }

    /// Takes the answer of the thread, if there is one. `pick` is the
    /// entry that is picked now: a job read for another one is dropped,
    /// and so is the one held. `now` is in seconds since 1970.
    fn take(&mut self, pick: Option<&str>, now: i64) {
        if self.picked.as_ref().is_some_and(|p| pick != Some(&p.id)) {
            self.picked = None;
            self.asked = None;
            self.answers += 1;
        }
        let Some(running) = &self.running else {
            return;
        };
        match running.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {}
            Ok(Answer::Looked(looks, designs)) => {
                if self.take_looks(looks, designs, now) {
                    self.answers += 1;
                }
            }
            Ok(Answer::Read(picked, said)) => {
                match said {
                    // A file that is gone needs no memory: a look sees it.
                    Ok(()) | Err(Unusable::Missing) => self.found.remove(&picked.id),
                    Err(why) => self.found.insert(picked.id.clone(), why),
                };
                self.looks.insert(picked.id.clone(), said);
                if pick == Some(&picked.id) {
                    self.picked = Some(picked);
                } else {
                    self.asked = None;
                }
                self.answers += 1;
            }
        }
        self.running = None;
    }

    /// The next thing to ask the disk, noted as asked: the look first,
    /// then the read of the picked entry `pick` with the file of its
    /// picture.
    fn next(
        &mut self,
        log: &Arc<CutLog>,
        (build, rows): (u64, &[JobRow]),
        finished: &HashSet<RowKey>,
        pick: Option<(&str, Option<PathBuf>)>,
    ) -> Option<Task> {
        if self.build != Some(build) {
            self.build = Some(build);
            if let Some(look) = self.next_look(log, rows, finished) {
                return Some(look);
            }
        }
        if self.due.is_some_and(|due| due <= Instant::now()) {
            self.due = None;
            let ids = self.waiting.union(&self.design_due).cloned().collect();
            return Some(Task::Look(ids, Arc::clone(log)));
        }
        let (id, picture) = pick?;
        if self.waiting.contains(id) {
            return None;
        }
        if self.read_of(id).is_some() || self.asked.as_deref() == Some(id) {
            return None;
        }
        self.asked = Some(id.to_string());
        Some(Task::Read(id.to_string(), picture))
    }

    /// The look at every entry in `rows`, when it is not the one made last.
    /// A job of this run that ended counts too: its line is in the log
    /// before its data is on disk.
    fn next_look(
        &mut self,
        log: &Arc<CutLog>,
        rows: &[JobRow],
        finished: &HashSet<RowKey>,
    ) -> Option<Task> {
        let entries: Vec<(String, i64)> = rows
            .iter()
            .filter_map(|r| match &r.key {
                RowKey::Entry(id) => Some((id.clone(), r.at)),
                RowKey::Job(_) => None,
            })
            .collect();
        let same = self.looked_at.as_ref().is_some_and(|was| {
            Arc::ptr_eq(&was.log, log) && was.finished == *finished && was.entries == entries
        });
        if same {
            return None;
        }
        let ids: HashSet<String> = entries.iter().map(|(id, _)| id.clone()).collect();
        self.looks.retain(|id, _| ids.contains(id));
        self.found.retain(|id, _| ids.contains(id));
        self.tries.retain(|id, _| ids.contains(id));
        self.waiting.retain(|id| ids.contains(id));
        self.design_due.retain(|id| ids.contains(id));
        self.designs.retain(|id, _| ids.contains(id));
        self.due = None;
        self.looked_at = Some(LookedAt {
            log: Arc::clone(log),
            finished: finished.clone(),
            entries,
        });
        (!ids.is_empty()).then(|| Task::Look(ids.into_iter().collect(), Arc::clone(log)))
    }

    /// Starts `task` on a thread of its own. Without a thread there is no
    /// answer, and the rows go on saying that FlatCraft looks.
    fn start(&mut self, task: Task, config_dir: PathBuf, ctx: &egui::Context) {
        let (tx, rx) = mpsc::channel();
        let files = self.files.clone();
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("flatcraft-kept-jobs".into())
            .spawn(move || {
                let _ = tx.send(work(&files, task, &config_dir));
                ctx.request_repaint();
            });
        self.running = started.is_ok().then_some(rx);
    }

    /// Jobs does not show: the next visit looks again, and reads again
    /// what could not be read.
    fn away(&mut self) {
        self.looked_at = None;
        self.build = None;
        self.waiting.clear();
        self.design_due.clear();
        self.due = None;
        if self.picked.as_ref().is_some_and(|p| p.job.is_none()) {
            self.picked = None;
            self.asked = None;
            self.answers += 1;
        }
    }
}

/// Does `task`. A crash over a file is a file that cannot be used.
fn work(files: &Files, task: Task, config_dir: &Path) -> Answer {
    match task {
        Task::Look(ids, log) => {
            let design = |id: &String| {
                let entry = log.get(id)?;
                let head = catch_unwind(AssertUnwindSafe(|| (files.design)(config_dir, entry)));
                let head = head.unwrap_or(Err(NoDesign::Damaged)).map(Arc::new);
                Some((id.clone(), head))
            };
            let designs = ids.iter().filter_map(design).collect();
            let looks = ids.into_iter().map(|id| {
                let look = catch_unwind(AssertUnwindSafe(|| (files.look)(config_dir, &id)));
                (id, look.unwrap_or(Err(Unusable::Damaged)))
            });
            Answer::Looked(looks.collect(), designs)
        }
        Task::Read(id, picture) => {
            let read = catch_unwind(AssertUnwindSafe(|| {
                let frozen = (files.read)(config_dir, &id)?.frozen;
                Ok(((files.fills)(&frozen), frozen))
            }));
            let (said, job, fills) = match read.unwrap_or(Err(Unusable::Damaged)) {
                Ok((fills, job)) => (Ok(()), Some(job), fills),
                Err(why) => (Err(why), None, Vec::new()),
            };
            let picture = catch_unwind(AssertUnwindSafe(|| {
                picture_of(job.as_deref(), picture.as_deref())
            }));
            Answer::Read(
                Picked {
                    id,
                    job,
                    fills,
                    picture: picture.ok().flatten().map(Arc::new),
                    unusable: said.err(),
                },
                said,
            )
        }
    }
}

/// The picture of an entry whose `job` has no plan to draw: the job's own,
/// else the `file` in the log.
fn picture_of(job: Option<&FrozenJob>, file: Option<&Path>) -> Option<Decoded> {
    if job.is_some_and(|job| preview::no_plan_reason(job, None).is_none()) {
        return None;
    }
    let decode = |png: &[u8]| decode(png, Shows::WholeAndDesign, preview::PICTURE_PX);
    job.and_then(|job| decode(&job.thumbnail))
        .or_else(|| decode(&super::read_picture(file?)?))
}

/// The entry the picked row is about when no job of this run backs it,
/// with the file of its picture.
fn picked_entry(rows: &[JobRow], pick: Option<&super::Pick>) -> Option<(String, Option<PathBuf>)> {
    let row = rows.iter().find(|r| pick.is_some_and(|p| p.key == r.key))?;
    let (RowKey::Entry(id), Source::Stored(_) | Source::Logged) = (&row.key, &row.source) else {
        return None;
    };
    let picture = match &row.thumb {
        Thumb::File(file) => Some(file.clone()),
        Thumb::None | Thumb::Png(_) => None,
    };
    Some((id.clone(), picture))
}

/// The job of the picked row when this run ran it again: its shapes came
/// from a file.
fn repeated_job<'a>(rows: &'a [JobRow], pick: Option<&super::Pick>) -> Option<&'a Arc<FrozenJob>> {
    let row = rows.iter().find(|r| pick.is_some_and(|p| p.key == r.key))?;
    match &row.source {
        Source::Live(job) if job.again.is_some() => Some(job),
        _ => None,
    }
}

impl FlatCraftApp {
    /// Takes what the disk said about the jobs of Recent and asks it what
    /// is new, on a thread of its own ([`Kept`]). Reads no file itself.
    /// Call it after [`FlatCraftApp::pump_jobs`], never while holding the
    /// session lock.
    pub(crate) fn pump_kept_jobs(&mut self, ctx: &egui::Context) {
        let now = self.now_seconds();
        let st = &mut self.ui.jobs;
        let before = st.kept.answers;
        let pick = picked_entry(&st.rows, st.picked.as_ref());
        st.kept.take(pick.as_ref().map(|(id, _)| id.as_str()), now);
        let shown = self.ui.workspace == Workspace::Jobs;
        if !shown {
            st.kept.away();
        }
        if st.kept.answers != before {
            self.pump_jobs();
        }
        let st = &mut self.ui.jobs;
        let project = st.picked_row().and_then(|r| r.project.clone());
        st.kept.look_for(project.as_deref(), shown, ctx);
        let repeated = repeated_job(&st.rows, st.picked.as_ref()).filter(|_| shown);
        st.kept.make_fills(repeated, ctx);
        if !shown || st.kept.running.is_some() {
            return;
        }
        let Some(log) = st.built.as_ref().map(|b| Arc::clone(&b.log)) else {
            return;
        };
        // The rows may be new, and the pick with them.
        let pick = picked_entry(&st.rows, st.picked.as_ref());
        let pick = pick.as_ref().map(|(id, file)| (id.as_str(), file.clone()));
        let Some(task) = st
            .kept
            .next(&log, (st.builds, &st.rows), &st.finished, pick)
        else {
            if let Some(due) = st.kept.due {
                ctx.request_repaint_after(due.saturating_duration_since(Instant::now()));
            }
            return;
        };
        let config_dir = lock(&self.session).config_dir.clone();
        self.ui.jobs.kept.start(task, config_dir, ctx);
    }
}

#[cfg(test)]
mod tests {
    use flatcraft_engine::cutlog;
    use flatcraft_engine::jobs::JobId;
    use flatcraft_engine::prefs::JobsListLimit;

    use super::*;
    use crate::ui::jobs::tree::{self, TreeInput};

    const LINE: &str = r#"{"kind":"cut","id":"bee","date":"2026-12-19T10:00:00Z","document":"Bee","plotter_id":"p","plotter":"P","material_id":"m","material":"M","mat_id":"mat","mat":"Mat","speed":5,"force":12,"passes":1,"strategy":"quality","size":{"bytes":900,"toolpaths":2,"cut_mm":300.0,"travel_mm":80.0},"target":{"kind":"usb"}}"#;

    /// A look comes again when the log changed or a job ended, whose line
    /// is in the log before its data is on disk; never for the same.
    #[test]
    fn a_look_comes_again_only_when_something_changed() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(cutlog::FILE), format!("{LINE}\n")).unwrap();
        let log = Arc::new(cutlog::read(dir.path()));
        let other = Arc::new(cutlog::read(dir.path()));
        let rows = tree::build(
            TreeInput {
                jobs: Vec::new(),
                frozen: &|_| None,
                log: &log,
                developer: false,
                tests: &HashSet::new(),
                config_dir: dir.path(),
                limit: JobsListLimit::Last(7),
                now: 0,
                kept: &HashMap::new(),
                stored: None,
            },
            &HashSet::new(),
        );
        assert_eq!(rows.len(), 1);
        let none = HashSet::new();
        let ended = HashSet::from([RowKey::Job(JobId(1))]);
        let mut kept = Kept::default();
        let mut wrong = Vec::new();
        for (what, log, finished, want) in [
            ("the first", &log, &none, true),
            ("nothing changed", &log, &none, false),
            ("a job ended", &log, &ended, true),
            ("another log", &other, &ended, true),
            ("nothing changed again", &other, &ended, false),
        ] {
            if kept.next_look(log, &rows, finished).is_some() != want {
                wrong.push(what);
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }

    /// The design of a job that just ended may come after its data: it is
    /// looked for again, a few times, and an old job's is not.
    #[test]
    fn a_design_that_comes_late_is_looked_for_again() {
        let now = 1_000_000;
        let mut kept = Kept {
            looked_at: Some(LookedAt {
                log: Arc::default(),
                finished: HashSet::new(),
                entries: vec![
                    ("new".into(), now),
                    ("old".into(), now - JUST_ENDED_S as i64 - 1),
                ],
            }),
            ..Kept::default()
        };
        let look = |id: &str| HashMap::from([(id.to_string(), Ok(()))]);
        let missing = |id: &str| HashMap::from([(id.to_string(), Err(NoDesign::Missing))]);
        kept.take_looks(look("old"), missing("old"), now);
        assert!(kept.due.is_none() && kept.designs.contains_key("old"));
        for _ in 0..LOOKS_AGAIN {
            kept.take_looks(look("new"), missing("new"), now);
            assert!(kept.due.is_some() && !kept.designs.contains_key("new"));
        }
        kept.take_looks(look("new"), missing("new"), now);
        assert!(kept.due.is_none() && kept.designs.contains_key("new"));
    }

    /// A file that crashes what reads it is one that cannot be used, and
    /// the picture in the log still shows.
    #[test]
    fn a_crash_over_a_file_is_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files {
            look: Arc::new(|_, id| if id == "bad" { panic!("look") } else { Ok(()) }),
            read: Arc::new(|_, _| panic!("read")),
            ..Files::default()
        };
        let ids = vec!["bad".to_string(), "good".to_string()];
        let look = Task::Look(ids, Arc::default());
        let Answer::Looked(looks, _) = work(&files, look, dir.path()) else {
            panic!("a look");
        };
        assert_eq!(looks["bad"], Err(Unusable::Damaged));
        assert_eq!(looks["good"], Ok(()));
        let file = dir.path().join("p.png");
        let png = tiny_skia::Pixmap::new(8, 8).unwrap().encode_png().unwrap();
        std::fs::write(&file, png).unwrap();
        let read = Task::Read("bad".into(), Some(file));
        let Answer::Read(picked, said) = work(&files, read, dir.path()) else {
            panic!("a read");
        };
        assert_eq!(said, Err(Unusable::Damaged));
        assert!(picked.job.is_none() && picked.picture.is_some());
    }
}
