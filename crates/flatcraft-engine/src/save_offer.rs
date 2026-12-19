//! Saving a design for a send: the start check of a job whose design had
//! no file or unsaved changes at the click offers to save it first, as it
//! was at the click, never over another file.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_device::fsio::Dir;

use crate::commands::project::{SaveParams, begin_save, save_with};
use crate::jobs::runner::{ONLY_THE_PERSON_SAVES, STARTED_ALREADY};
use crate::jobs::{FrozenJob, JobId, JobRunner};
use crate::session::{CommandError, DocState, Origin, Session};

/// Where the design of a job is saved.
#[derive(Debug, Clone, PartialEq)]
pub enum SaveTarget {
    /// Over the document's own file ("Save the changes").
    Over,
    /// A new file `<folder>/<name>.flatcraft`, never over an existing one (a document
    /// without a file, or "Save as a new file, keep the old one").
    NewFile { folder: PathBuf, name: String },
}

/// What the start check of a job offers to save.
#[derive(Debug, Clone, PartialEq)]
pub enum JobOffer {
    /// No area: clean at the click, an agent's job, a later step, or the document is closed.
    None,
    /// No file at the click: name, folder and the tick box.
    NoFile,
    /// A file with unsaved changes at the click: the three choices.
    Changes(PathBuf),
    /// Saved meanwhile exactly as clicked: no area; Start notes this path on the job.
    Adopt(PathBuf),
    /// Changed since the click: a note, no choices; the job goes without saving.
    Changed,
}

/// The extension of a project file, without the dot.
pub const EXTENSION: &str = "flatcraft";

/// The file name is empty.
pub const NO_NAME: &str = "Type a file name first.";

/// The file name holds a character no file name can hold.
pub const BAD_NAME: &str = "A file name cannot hold / \\ : * ? \" < > or |. Type another name.";

/// The design changed after the click: saving it now would not save the job.
pub const CHANGED_SINCE_SEND: &str = "The design changed after Send, so this job no longer matches it. Start it without saving, or send it again.";

/// [`save_for_job`] when the start check offers nothing to save.
pub const NOTHING_TO_SAVE: &str =
    "Nothing to save for this job. Its design is saved already, or it was closed.";

/// "Save the changes" for a design that has no file yet.
pub const NO_FILE_YET: &str = "This design has no file yet. Give it a name and a folder.";

/// The folder picked for a new file is not there (or is no folder).
pub fn folder_gone(dir: &Path) -> String {
    format!(
        "The folder {} is not there any more. Pick another folder.",
        dir.display()
    )
}

/// Why `name` cannot be a file name: empty ([`NO_NAME`]) or holding a
/// character a file name cannot hold ([`BAD_NAME`]). `None` when it is fine.
pub fn name_problem(name: &str) -> Option<&'static str> {
    let stem = stem_of(name);
    if stem.is_empty() {
        return Some(NO_NAME);
    }
    if stem.chars().any(|c| {
        matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control()
    }) {
        return Some(BAD_NAME);
    }
    None
}

/// `name` trimmed, without a trailing ".flatcraft" (any case).
fn stem_of(name: &str) -> &str {
    let name = name.trim();
    let dotted = EXTENSION.len() + 1;
    match name.len().checked_sub(dotted).and_then(|cut| {
        let tail = name.get(cut..)?;
        (tail.starts_with('.') && tail[1..].eq_ignore_ascii_case(EXTENSION)).then_some(cut)
    }) {
        Some(cut) => name[..cut].trim_end(),
        None => name,
    }
}

/// `<folder>/<name>.flatcraft`, or with " 2", " 3"... before the extension when taken.
/// A trailing ".flatcraft" (any case) in `name` is dropped first; the name is trimmed.
pub fn free_path(folder: &Path, name: &str) -> PathBuf {
    file_names(name)
        .map(|file| folder.join(file))
        .find(|p| p.symlink_metadata().is_err())
        .expect("a free number")
}

/// `<name>.flatcraft`, then `<name> 2.flatcraft`, `<name> 3.flatcraft`...
/// (`name` as [`free_path`] takes it).
fn file_names(name: &str) -> impl Iterator<Item = String> + '_ {
    let stem = stem_of(name);
    std::iter::once(format!("{stem}.{EXTENSION}"))
        .chain((2u64..).map(move |n| format!("{stem} {n}.{EXTENSION}")))
}

/// `<stem> <YYYY-MM-DD>`; an old " YYYY-MM-DD" or " YYYY-MM-DD N" at the end of `stem` is replaced.
pub fn copy_name(stem: &str, today: jiff::civil::Date) -> String {
    let date = format!(
        "{:04}-{:02}-{:02}",
        today.year(),
        today.month(),
        today.day()
    );
    let base = without_date(stem).trim_end();
    if base.is_empty() {
        date
    } else {
        format!("{base} {date}")
    }
}

/// `stem` without a trailing " YYYY-MM-DD" or " YYYY-MM-DD N".
fn without_date(stem: &str) -> &str {
    let numbered = stem
        .rsplit_once(' ')
        .filter(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|(head, _)| strip_date(head));
    numbered.or_else(|| strip_date(stem)).unwrap_or(stem)
}

/// `s` without a trailing " YYYY-MM-DD", if it ends in one.
fn strip_date(s: &str) -> Option<&str> {
    let (head, tail) = s.rsplit_once(' ')?;
    let b = tail.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    (b.len() == 10 && b[4] == b'-' && b[7] == b'-' && digits(0..4) && digits(5..7) && digits(8..10))
        .then_some(head)
}

/// The file the person saved the design of their job `id` to meanwhile,
/// exactly as clicked ([`JobOffer::Adopt`]): a start that does not go
/// through the window's start check (an agent's `jobs.start`) notes it on
/// the job as the window's Start does. `None` for an agent's job, a job
/// noted already and any other offer. Takes the runner's lock after the
/// session's.
pub fn adopted(s: &Session, id: JobId) -> Option<PathBuf> {
    let job = s.jobs.frozen(id)?;
    let live = job
        .at_click
        .and_then(|at| s.doc_index(at.doc_id).ok())
        .map(|i| &s.docs[i]);
    match job_offer(&job, s.jobs.saved_path(id).as_deref(), live) {
        JobOffer::Adopt(path) => Some(path),
        _ => None,
    }
}

/// What the start check offers for job `job`, given the path already noted on it
/// (`JobRunner::saved_path`) and the live document (`None`: closed).
pub fn job_offer(job: &FrozenJob, noted: Option<&Path>, live: Option<&DocState>) -> JobOffer {
    if noted.is_some() || job.origin == Origin::Agent {
        return JobOffer::None;
    }
    let (Some(at), Some(live)) = (job.at_click, live) else {
        return JobOffer::None;
    };
    if live.id() != at.doc_id {
        return JobOffer::None;
    }
    let same = live.revision() == at.revision;
    // Saved meanwhile, exactly as clicked: a save that moved links raised
    // the revision, `saved_from` still names the clicked one.
    if !live.dirty
        && let Some(path) = &live.path
        && (at.dirty || job.path.is_none())
        && (same || live.saved_from == Some(at.revision))
    {
        return JobOffer::Adopt(path.clone());
    }
    if same {
        match &job.path {
            None => JobOffer::NoFile,
            Some(path) if at.dirty => JobOffer::Changes(path.clone()),
            Some(_) => JobOffer::None,
        }
    } else if job.path.is_none() || at.dirty {
        JobOffer::Changed
    } else {
        JobOffer::None
    }
}

/// The file a [`SaveTarget::NewFile`] writes: a good name in a folder that
/// is there, at the next free number, reserved (see [`Reserved`]).
pub(crate) fn new_file(folder: &Path, name: &str) -> Result<Reserved, CommandError> {
    if let Some(problem) = name_problem(name) {
        return Err(CommandError::Refused(problem.into()));
    }
    if !folder.is_dir() {
        return Err(CommandError::Refused(folder_gone(folder)));
    }
    let failed =
        |e: std::io::Error| CommandError::Failed(format!("cannot write {}: {e}", folder.display()));
    let dir = folder
        .canonicalize()
        .and_then(|real| Dir::open(&real))
        .map_err(failed)?;
    for file in file_names(name) {
        let file = std::ffi::OsString::from(file);
        match dir.create_new(&file) {
            Ok(_) => {
                return Ok(Reserved {
                    path: folder.join(&file),
                    dir,
                    name: file,
                    keep: false,
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(failed(e)),
        }
    }
    unreachable!("a free number")
}

/// A new project file, created empty and exclusively (never over a file,
/// folder or link of that name) before it is written, so nothing that
/// appears at the name meanwhile is written over: the save renames its
/// file onto this one. Removed again when dropped before [`Reserved::keep`]
/// (the save was refused or failed).
#[derive(Debug)]
pub(crate) struct Reserved {
    dir: Dir,
    name: std::ffi::OsString,
    path: PathBuf,
    keep: bool,
}

impl Reserved {
    /// The reserved file, in the folder as it was given.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The file is written: it stays.
    pub(crate) fn keep(mut self) {
        self.keep = true;
    }
}

impl Drop for Reserved {
    fn drop(&mut self) {
        if !self.keep {
            let _ = self.dir.remove_file(&self.name);
        }
    }
}

/// Clears this save's mark of a job ([`JobRunner::end_saving`]) when the
/// save ends, written, refused, failed or panicked. Armed only once this
/// save's [`JobRunner::begin_saving`] succeeded, so a refused save never
/// clears the mark of another save of the job.
struct Unmark<'a> {
    runner: &'a JobRunner,
    id: JobId,
    armed: std::cell::Cell<bool>,
}

impl Drop for Unmark<'_> {
    fn drop(&mut self) {
        if self.armed.get() {
            self.runner.end_saving(self.id);
        }
    }
}

/// Saves the document of job `id` (waiting at its first start check) to `target` and
/// notes the path on the job. Not a registry command; refuses an agent's job.
///
/// The check that the design is still as clicked and the snapshot the
/// file is written from share one hold of the session lock, so the file
/// never holds a state the job did not cut. While it runs, no agent
/// starts the job ([`JobRunner::begin_saving`]).
pub fn save_for_job(
    session: &Mutex<Session>,
    id: JobId,
    target: &SaveTarget,
) -> Result<PathBuf, CommandError> {
    let runner: Arc<JobRunner> =
        Arc::clone(&session.lock().unwrap_or_else(PoisonError::into_inner).jobs);
    // Dropped last: the path is noted on the job before an agent may start it.
    let unmark = Unmark {
        runner: &runner,
        id,
        armed: std::cell::Cell::new(false),
    };
    let mut chosen = None;
    save_with(session, &mut |s| {
        // Lock order: the session, then the runner.
        let view = runner
            .get(id)
            .ok_or_else(|| CommandError::NotFound(format!("job {}", id.0)))?;
        if view.origin == Origin::Agent {
            return Err(CommandError::Refused(ONLY_THE_PERSON_SAVES.into()));
        }
        runner.begin_saving(id)?;
        unmark.armed.set(true);
        let job = runner
            .frozen(id)
            .ok_or_else(|| CommandError::Refused(STARTED_ALREADY.into()))?;
        let index = job.at_click.and_then(|at| s.doc_index(at.doc_id).ok());
        let live = index.map(|i| &s.docs[i]);
        match job_offer(&job, runner.saved_path(id).as_deref(), live) {
            JobOffer::NoFile | JobOffer::Changes(_) => {}
            JobOffer::Changed => return Err(CommandError::Refused(CHANGED_SINCE_SEND.into())),
            JobOffer::None | JobOffer::Adopt(_) => {
                return Err(CommandError::Refused(NOTHING_TO_SAVE.into()));
            }
        }
        let index = index.expect("an offer has a live document");
        let (path, reserved) = match target {
            SaveTarget::Over => (
                job.path
                    .clone()
                    .ok_or_else(|| CommandError::Refused(NO_FILE_YET.into()))?,
                None,
            ),
            SaveTarget::NewFile { folder, name } => {
                let reserved = new_file(folder, name)?;
                (reserved.path().to_path_buf(), Some(reserved))
            }
        };
        let params = SaveParams {
            path: Some(path.clone()),
            doc_id: Some(s.docs[index].id()),
        };
        let mut begun = begin_save(s, params, Origin::User)?;
        begun.reserved = reserved;
        chosen = Some(path);
        Ok(begun)
    })?;
    let path = chosen.expect("begun");
    // Refused when the job was cancelled or started meanwhile: the file is
    // written and the document is that file all the same.
    let _ = runner.note_saved(id, path.clone(), Origin::User);
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    #[test]
    fn a_taken_name_gets_the_next_free_number() {
        let dir = tempfile::tempdir().unwrap();
        let empty = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Card.flatcraft"), b"x").unwrap();
        std::fs::write(dir.path().join("Card 2.flatcraft"), b"x").unwrap();
        assert_eq!(
            free_path(dir.path(), "Card"),
            dir.path().join("Card 3.flatcraft")
        );
        assert_eq!(
            free_path(empty.path(), " Card "),
            empty.path().join("Card.flatcraft")
        );
    }

    #[test]
    fn a_typed_extension_is_not_doubled() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            free_path(dir.path(), "Card.FlatCraft"),
            dir.path().join("Card.flatcraft")
        );
    }

    #[test]
    fn copy_name_replaces_an_old_date() {
        let today = date(2026, 12, 18);
        assert_eq!(copy_name("Card", today), "Card 2026-12-18");
        assert_eq!(copy_name("Card 2026-11-02", today), "Card 2026-12-18");
        assert_eq!(copy_name("Card 2026-11-02 3", today), "Card 2026-12-18");
        assert_eq!(copy_name("Year 2026", today), "Year 2026 2026-12-18");
    }

    #[test]
    fn bad_names_are_refused_with_a_reason() {
        assert_eq!(name_problem(""), Some(NO_NAME));
        assert_eq!(name_problem("   "), Some(NO_NAME));
        for bad in ["a/b", "a:b", "a\\b", "a?b"] {
            assert_eq!(name_problem(bad), Some(BAD_NAME), "{bad}");
        }
        assert_eq!(name_problem("Card 2026-12-18"), None);
        assert!(!include_str!("save_offer.rs").contains('\u{2014}'));
        assert!(!folder_gone(Path::new("/x")).contains('\u{2014}'));
    }

    /// A save refused after its new file was reserved (here the folder is
    /// swapped for a link before the write's folder opens) leaves no empty
    /// placeholder behind in the folder it reserved in.
    #[cfg(unix)]
    #[test]
    fn a_refused_save_after_the_reservation_leaves_no_placeholder() {
        let config = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(config.path()).unwrap();
        std::fs::create_dir_all(config.path().join("output")).unwrap();
        crate::machines::Machines::seeded(Some(config.path().join("output")))
            .save(config.path())
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        let mut s = Session::new(profiles, prefs, false, config.path().to_path_buf());
        s.execute(
            "object.import_svg",
            serde_json::json!({
                "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect x="2" y="2" width="5" height="5"/></svg>"#,
                "name": "sq",
            }),
            Origin::User,
        )
        .unwrap();
        let doc_id = s.doc().id();
        let s = Mutex::new(s);
        let real = elsewhere.path().join("real");
        let moved = elsewhere.path().join("moved");
        let other = elsewhere.path().join("other");
        std::fs::create_dir(&real).unwrap();
        std::fs::create_dir(&other).unwrap();
        let (from, to, link) = (real.clone(), moved.clone(), other.clone());
        crate::commands::project::tests::set_before_open(move || {
            std::fs::rename(&from, &to).unwrap();
            std::os::unix::fs::symlink(&link, &from).unwrap();
        });
        let r = crate::unlocked::queue_window_send_saving(
            &s,
            doc_id,
            crate::machines::SEED_PROFILE,
            None,
            None,
            &SaveTarget::NewFile {
                folder: real.clone(),
                name: "Tags".into(),
            },
        );
        assert!(moved.is_dir(), "the swap ran after the reservation");
        assert!(r.is_err(), "{r:?}");
        let left: Vec<_> = std::fs::read_dir(&moved)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert!(left.is_empty(), "a placeholder was left: {left:?}");
        assert_eq!(std::fs::read_dir(&other).unwrap().count(), 0);
    }
}
