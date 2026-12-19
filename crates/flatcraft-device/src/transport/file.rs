//! File Output: writes the job bytes, a listing and a byte log to a directory.
//!
//! For one job named `name` with extension `ext` it writes:
//! - `<name>.<ext>`: the exact job bytes,
//! - `<name>.<ext>.txt`: one line per command, `command<TAB># note`,
//! - `<name>.bytelog.jsonl`: the bytes as the capture fixtures log them.
//!
//! When one of these names is taken, `-2`, `-3` and so on are appended to
//! `name`. The three names are taken with `create_new` (empty files) before
//! anything is written, so a file that appears meanwhile is never replaced.
//! Every file is then written to a temp file of its own (see
//! `flatcraft_core::fsio::Dir::write_temp`) and renamed over its empty
//! placeholder, so a half-written file never shows up under its real name.
//! Every step goes through one handle of the folder (`fsio::Dir`), so a
//! folder on the path swapped for a link meanwhile cannot redirect a file.
//! A crash before the renames can leave empty placeholders; an empty job
//! file is never a job. Leftover temp files never block a name.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_core::fsio::Dir as Folder;

use super::{RunControl, SendReport, Transport, TransportError, split_commands};
use crate::bytelog::{ByteLog, Dir};
use crate::gpgl::{CheckedJob, ListingLine};
use crate::profile::JobLanguage;

/// Highest suffix tried before giving up.
const MAX_SUFFIX: u32 = 10_000;

#[derive(Debug, Clone)]
pub struct FileTransport {
    dir: PathBuf,
    /// The folder opened when it was checked, with the names below it that
    /// do not exist yet; `None`: opened from `dir` when a job is sent.
    checked: Option<(Arc<Folder>, Vec<OsString>)>,
    /// The folder as the person set it, for reports and errors; `dir` may
    /// be its resolved form.
    shown: Option<PathBuf>,
    extension: String,
}

impl FileTransport {
    /// Writes into the folder `dir`, made when it does not exist and
    /// opened when a job is sent.
    pub fn new(dir: PathBuf, extension: String) -> Self {
        Self {
            dir,
            checked: None,
            shown: None,
            extension,
        }
    }

    /// Writes into the folder `base` opened when it was checked (see
    /// [`Folder::open_deepest`]), below it into the folders `missing`, which
    /// are made through that handle when a job is sent. A change of the
    /// path after the check cannot redirect the files.
    pub fn in_checked_dir(base: Folder, missing: Vec<OsString>, extension: String) -> Self {
        let mut dir = base.path().to_path_buf();
        dir.extend(&missing);
        Self {
            dir,
            checked: Some((Arc::new(base), missing)),
            shown: None,
            extension,
        }
    }

    /// Writes into `dir` (see [`FileTransport::new`]) but names `shown`
    /// in the report and in errors: the folder as the person set it, when
    /// `dir` is its resolved form.
    pub fn with_shown_dir(mut self, shown: PathBuf) -> Self {
        self.shown = Some(shown);
        self
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// `path` in or at [`FileTransport::dir`], as the shown folder names it.
    fn shown(&self, path: &Path) -> PathBuf {
        match (&self.shown, path.strip_prefix(&self.dir)) {
            (Some(shown), Ok(rel)) if rel.as_os_str().is_empty() => shown.clone(),
            (Some(shown), Ok(rel)) => shown.join(rel),
            _ => path.to_path_buf(),
        }
    }

    fn io_error(&self, what: &str, path: &Path, e: std::io::Error) -> TransportError {
        io_error(what, &self.shown(path), e)
    }

    /// The three target names for `stem`.
    fn targets(&self, stem: &str) -> [OsString; 3] {
        let ext = &self.extension;
        [
            format!("{stem}.{ext}").into(),
            format!("{stem}.{ext}.txt").into(),
            format!("{stem}.bytelog.jsonl").into(),
        ]
    }

    /// The folder to write into, opened (and made) for this job.
    fn open(&self) -> Result<Folder, TransportError> {
        let opened = match &self.checked {
            Some((base, missing)) => base.create_dirs(missing),
            None => std::fs::create_dir_all(&self.dir)
                .and_then(|()| self.dir.canonicalize())
                .and_then(|real| Folder::open(&real)),
        };
        opened.map_err(|e| self.io_error("create", &self.dir, e))
    }

    /// Takes the first stem (`name`, `name-2`, ...) whose three files are
    /// all free, with empty placeholders (see [`reserve`]).
    fn take_targets(&self, dir: &Folder, name: &str) -> Result<[OsString; 3], TransportError> {
        for n in 1..=MAX_SUFFIX {
            let stem = if n == 1 {
                name.to_string()
            } else {
                format!("{name}-{n}")
            };
            let targets = self.targets(&stem);
            if reserve(dir, &targets).map_err(|e| self.io_error("create", &self.dir, e))? {
                return Ok(targets);
            }
        }
        Err(TransportError::Io(format!(
            "there are already {MAX_SUFFIX} jobs named '{name}' in {}",
            self.shown(&self.dir).display()
        )))
    }
}

/// Creates every target in `dir` as a new empty file (`create_new`, which
/// also refuses a dangling link). Returns false and gives back the names it
/// took when one of them exists already.
fn reserve(dir: &Folder, targets: &[OsString]) -> std::io::Result<bool> {
    let mut taken: Vec<&OsStr> = Vec::new();
    for t in targets {
        match dir.create_new(t) {
            Ok(_) => taken.push(t),
            Err(e) => {
                for t in &taken {
                    let _ = dir.remove_file(t);
                }
                return if e.kind() == std::io::ErrorKind::AlreadyExists {
                    Ok(false)
                } else {
                    Err(e)
                };
            }
        }
    }
    Ok(true)
}

/// A file name part made only of `[A-Za-z0-9._-]`, not empty and not
/// starting with a dot.
fn valid_part(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn io_error(what: &str, path: &Path, e: std::io::Error) -> TransportError {
    TransportError::Io(format!("cannot {what} {}: {e}", path.display()))
}

/// Writes every `(target, data)` pair in `dir` through a temp file of its
/// own and renames them in order over their placeholders. On any error it
/// removes the temp files it created and every target (placeholder or
/// renamed), so a failed job leaves nothing behind and never deletes a
/// file it did not write.
fn write_all_atomic(
    dir: &Folder,
    files: &[(&OsStr, &[u8])],
    io_error: impl Fn(&str, &Path, std::io::Error) -> TransportError,
) -> Result<(), TransportError> {
    let mut created: Vec<OsString> = Vec::new();
    let at = |name: &OsStr| dir.path().join(name);
    let result = (|| {
        for (target, data) in files {
            let tmp = dir
                .write_temp(target, data, None)
                .map_err(|e| io_error("write", &at(target), e))?;
            created.push(tmp);
        }
        for ((target, _), tmp) in files.iter().zip(&created) {
            dir.rename(tmp, target)
                .map_err(|e| io_error("write", &at(target), e))?;
        }
        Ok(())
    })();
    if result.is_err() {
        for tmp in &created {
            let _ = dir.remove_file(tmp);
        }
        for (target, _) in files {
            let _ = dir.remove_file(target);
        }
    }
    result
}

impl Transport for FileTransport {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        name: &str,
        log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        if !valid_part(name) {
            return Err(TransportError::Io(format!(
                "'{name}' is not a usable job name: use only letters, digits, '.', '_' and '-', and do not start with '.'"
            )));
        }
        if !valid_part(&self.extension) {
            return Err(TransportError::Io(format!(
                "'{}' is not a usable file extension",
                self.extension
            )));
        }

        let commands = match job.language() {
            JobLanguage::Gpgl(_) => split_commands(&job.bytes),
            JobLanguage::Hpgl(_) => crate::hpgl::split_commands(&job.bytes),
        };
        let mut job_log = ByteLog::new();
        for c in &commands {
            job_log.push(Dir::Out, c);
        }
        let listing = listing_text(&job.listing);
        let jsonl = job_log.to_jsonl();

        let dir = self.open()?;
        let [bytes_name, txt_name, log_name] = self.take_targets(&dir, name)?;
        // The job file is filled last: once it has its bytes, its listing
        // and log are complete too. Until then it is an empty placeholder.
        write_all_atomic(
            &dir,
            &[
                (&txt_name, listing.as_bytes()),
                (&log_name, jsonl.as_bytes()),
                (&bytes_name, &job.bytes),
            ],
            |what, path, e| self.io_error(what, path, e),
        )?;

        for c in &commands {
            log.push(Dir::Out, c);
        }
        ctl.progress(1.0);
        Ok(SendReport {
            files: [bytes_name, txt_name, log_name]
                .iter()
                .map(|n| self.shown(&self.dir.join(n)))
                .collect(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

/// The listing as the `<name>.<ext>.txt` file has it: one `<command>\t# <note>`
/// line per entry. A note that holds a line break is put on one line.
pub fn listing_text(lines: &[ListingLine]) -> String {
    let mut out = String::new();
    for l in lines {
        let note = l.note.replace(['\n', '\r'], " ");
        out.push_str(&format!("{}\t# {note}\n", l.command));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(d: &tempfile::TempDir) -> Folder {
        Folder::open(&d.path().canonicalize().unwrap()).unwrap()
    }

    #[test]
    fn the_listing_text_has_one_line_per_entry() {
        let lines = [
            ListingLine {
                command: "H".into(),
                note: "home".into(),
            },
            ListingLine {
                command: "FC18".into(),
                note: "blade\noffset\r18".into(),
            },
        ];
        assert_eq!(listing_text(&lines), "H\t# home\nFC18\t# blade offset 18\n");
    }

    #[test]
    fn reserving_never_takes_a_name_that_appeared_meanwhile() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        // b appears after the job picked its names.
        std::fs::write(&b, "someone else's").unwrap();
        let names = [OsString::from("a.txt"), OsString::from("b.txt")];
        assert!(!reserve(&open(&dir), &names).unwrap());
        assert!(!a.exists(), "the reservation of a is given back");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "someone else's");
    }

    #[test]
    fn a_failed_later_file_removes_the_earlier_files() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let d = open(&dir);
        assert!(reserve(&d, &[OsString::from("a.txt")]).unwrap());
        // b is not a plain file name, so its temp file cannot be created.
        let files: [(&OsStr, &[u8]); 2] = [
            (OsStr::new("a.txt"), b"1"),
            (OsStr::new("missing/b.txt"), b"2"),
        ];
        let e = write_all_atomic(&d, &files, io_error).unwrap_err();
        assert!(matches!(e, TransportError::Io(_)), "{e:?}");
        assert!(!a.exists());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert!(left.is_empty(), "{left:?}");
    }
}
