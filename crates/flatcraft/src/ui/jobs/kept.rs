//! What the disk says about the jobs of Recent: whether the data of each
//! entry is there ([`stored::look`]), and the whole job of the picked one
//! ([`stored::read`]) for the preview, with its picture and its material
//! colour fills.
//!
//! All of it happens on a thread of its own, one at a time: a disk that
//! hangs holds that thread and nothing else. The answer comes by channel
//! with a repaint. Nothing is asked again while nothing changed: the look
//! only when the cut log changed, a job ended or Jobs is shown again, the
//! read only when the pick changed.
//!
//! Anybody can edit the files, so what the window draws of them is made
//! or measured here first ([`preview::material_fills`],
//! [`preview::no_plan_reason`]).

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use flatcraft_engine::cutlog::CutLog;
use flatcraft_engine::jobs::FrozenJob;
use flatcraft_engine::jobs::stored::{self, StoredJob, Unusable};

use super::tree::{JobRow, RowKey, Source, Thumb};
use super::{FlatCraftApp, preview};
use crate::ui::canvas::MaterialFill;
use crate::ui::{Workspace, lock};

/// Whether the data of an entry (by its id, in the config dir) is there.
pub type Look = Arc<dyn Fn(&Path, &str) -> Result<(), Unusable> + Send + Sync>;
/// The whole job of an entry.
pub type ReadJob = Arc<dyn Fn(&Path, &str) -> Result<StoredJob, Unusable> + Send + Sync>;

/// How the files are read; tests replace it.
#[derive(Clone)]
pub struct Files {
    pub look: Look,
    pub read: ReadJob,
}

impl Default for Files {
    fn default() -> Self {
        Self {
            look: Arc::new(stored::look),
            read: Arc::new(stored::read),
        }
    }
}

/// The job of the picked entry as the disk has it.
pub(super) struct Picked {
    id: String,
    /// `None` when there is no job to read: the picture is all there is.
    job: Option<Arc<FrozenJob>>,
    /// The material colour fills of each step of `job`.
    pub fills: Vec<Vec<MaterialFill>>,
    /// The picture, when `job` has no plan to draw.
    pub picture: Option<Arc<egui::ColorImage>>,
}

impl Picked {
    /// Whether `job` is the one read.
    pub fn is_of(&self, job: &Arc<FrozenJob>) -> bool {
        self.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, job))
    }
}

/// What to do on the thread.
enum Task {
    Look(Vec<String>),
    /// The entry, and the file of its picture in the log.
    Read(String, Option<PathBuf>),
}

enum Answer {
    Looked(HashMap<String, Result<(), Unusable>>),
    Read(Picked, Result<(), Unusable>),
}

/// What a look was made for.
struct LookedAt {
    /// Held, so another log never has its address.
    log: Arc<CutLog>,
    finished: HashSet<RowKey>,
    entries: Vec<String>,
}

/// The answers of the disk and the thread that asks it.
#[derive(Default)]
pub struct Kept {
    pub files: Files,
    /// The answer for each entry looked at.
    pub(super) looks: HashMap<String, Result<(), Unusable>>,
    /// The entries a read found unusable though a look finds nothing: it
    /// reads only the head of the file. Until a read says otherwise.
    found: HashMap<String, Unusable>,
    pub(super) picked: Option<Picked>,
    /// The entry whose read runs or was asked for last.
    asked: Option<String>,
    looked_at: Option<LookedAt>,
    /// The build of the rows `looked_at` was compared with last.
    build: Option<u64>,
    running: Option<Receiver<Answer>>,
    /// Goes up with every answer that changes a row.
    pub(super) answers: u64,
}

impl Kept {
    /// True while the thread is at work.
    pub fn looking(&self) -> bool {
        self.running.is_some()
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
    /// and so is the one held.
    fn take(&mut self, pick: Option<&str>) {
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
            Ok(Answer::Looked(mut looks)) => {
                self.found.retain(|id, _| looks.contains_key(id));
                for (id, why) in &self.found {
                    if let Some(look) = looks.get_mut(id).filter(|l| l.is_ok()) {
                        *look = Err(*why);
                    }
                }
                if self.looks != looks {
                    self.looks = looks;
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
        let (id, picture) = pick?;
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
        let entries: Vec<String> = rows
            .iter()
            .filter_map(|r| match &r.key {
                RowKey::Entry(id) => Some(id.clone()),
                RowKey::Job(_) => None,
            })
            .collect();
        let same = self.looked_at.as_ref().is_some_and(|was| {
            Arc::ptr_eq(&was.log, log) && was.finished == *finished && was.entries == entries
        });
        if same {
            return None;
        }
        self.looked_at = Some(LookedAt {
            log: Arc::clone(log),
            finished: finished.clone(),
            entries: entries.clone(),
        });
        (!entries.is_empty()).then_some(Task::Look(entries))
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
        Task::Look(ids) => Answer::Looked(
            ids.into_iter()
                .map(|id| {
                    let look = catch_unwind(AssertUnwindSafe(|| (files.look)(config_dir, &id)));
                    (id, look.unwrap_or(Err(Unusable::Damaged)))
                })
                .collect(),
        ),
        Task::Read(id, picture) => {
            let read = catch_unwind(AssertUnwindSafe(|| {
                let frozen = (files.read)(config_dir, &id)?.frozen;
                Ok((preview::fills_by_step(&frozen), frozen))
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
                },
                said,
            )
        }
    }
}

/// The picture of an entry whose `job` has no plan to draw: the job's own,
/// else the `file` in the log.
fn picture_of(job: Option<&FrozenJob>, file: Option<&Path>) -> Option<egui::ColorImage> {
    if job.is_some_and(|job| preview::no_plan_reason(job, None).is_none()) {
        return None;
    }
    let decode = |png: &[u8]| super::picture_image(png, preview::PICTURE_PX);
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

impl FlatCraftApp {
    /// Takes what the disk said about the jobs of Recent and asks it what
    /// is new, on a thread of its own ([`Kept`]). Reads no file itself.
    /// Call it after [`FlatCraftApp::pump_jobs`], never while holding the
    /// session lock.
    pub(crate) fn pump_kept_jobs(&mut self, ctx: &egui::Context) {
        let st = &mut self.ui.jobs;
        let before = st.kept.answers;
        let pick = picked_entry(&st.rows, st.picked.as_ref());
        st.kept.take(pick.as_ref().map(|(id, _)| id.as_str()));
        let shown = self.ui.workspace == Workspace::Jobs;
        if !shown {
            st.kept.away();
        }
        if st.kept.answers != before {
            self.pump_jobs();
        }
        let st = &mut self.ui.jobs;
        if !shown || st.kept.looking() {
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

    /// A file that crashes what reads it is one that cannot be used, and
    /// the picture in the log still shows.
    #[test]
    fn a_crash_over_a_file_is_a_damaged_file() {
        let dir = tempfile::tempdir().unwrap();
        let files = Files {
            look: Arc::new(|_, id| if id == "bad" { panic!("look") } else { Ok(()) }),
            read: Arc::new(|_, _| panic!("read")),
        };
        let ids = vec!["bad".to_string(), "good".to_string()];
        let Answer::Looked(looks) = work(&files, Task::Look(ids), dir.path()) else {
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
