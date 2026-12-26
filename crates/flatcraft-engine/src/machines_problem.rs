//! A `machines.toml` that cannot be read. FlatCraft never writes over such
//! a file ([`crate::machines::Machines::update`]); a damaged one is also
//! copied beside it, so it survives a repair that goes wrong.

use std::io::{self, Write as _};
use std::path::Path;

use crate::machines::FILE_NAME;

/// The start of the name of a copy of a damaged file.
const COPY_PREFIX: &str = "machines.damaged-";

/// What is wrong with the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    /// It was read, and what it says cannot be understood.
    Damaged,
    /// It cannot be opened: no permission, or another error of the system.
    NoAccess,
    /// A folder is where the file should be.
    Folder,
}

/// The file cannot be read right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachinesProblem {
    pub kind: ProblemKind,
    /// The technical reason, one line, without the file's path.
    pub reason: String,
    /// The name of the copy of a damaged file, beside it.
    pub kept: Option<String>,
    /// The session started with the problem, so it shows the default
    /// machines; else it keeps the ones it had.
    pub defaults: bool,
    /// Counts the problems of this process: a new number after the file was
    /// fine, or when another thing is wrong.
    pub episode: u64,
}

impl MachinesProblem {
    /// What an agent reads in `machines.list`.
    pub fn for_agent(&self) -> String {
        let reason = self.reason.trim_end_matches('.');
        let what = match self.kind {
            ProblemKind::Damaged => format!("is damaged: {reason}"),
            ProblemKind::NoAccess => format!("cannot be opened: {reason}"),
            ProblemKind::Folder => "is a folder, not a file".into(),
        };
        let shown = if self.defaults {
            "These are the default machines, not the person's."
        } else {
            "These are the machines as they were before."
        };
        let kept = (self.kept.as_ref())
            .map(|name| format!(" A copy of the damaged file is beside it: {name}."))
            .unwrap_or_default();
        format!(
            "The file with the machines ({FILE_NAME}) {what}. {shown} Nothing is saved over it, so changes to machines are lost when FlatCraft quits. Tell the person to repair the file or put back a copy.{kept}"
        )
    }
}

/// Why the file was not read.
#[derive(Debug)]
pub(crate) enum ReadError {
    /// There is no file.
    Missing(String),
    /// It cannot be opened.
    Unopened(ProblemKind, String),
    /// What it holds cannot be understood.
    Damaged { reason: String, bytes: Vec<u8> },
}

impl ReadError {
    /// The full sentence, with the path.
    pub(crate) fn message(&self, path: &Path) -> String {
        match self {
            Self::Missing(e) | Self::Unopened(_, e) => {
                format!("cannot read {}: {e}", path.display())
            }
            Self::Damaged { reason, .. } => format!("{} is broken: {reason}", path.display()),
        }
    }
}

/// The problem of a process, from one read of the file to the next.
#[derive(Debug, Clone, Default)]
pub(crate) struct ProblemState {
    problem: Option<MachinesProblem>,
    episodes: u64,
}

impl ProblemState {
    pub(crate) fn get(&self) -> Option<&MachinesProblem> {
        self.problem.as_ref()
    }

    /// Takes what a read of the file in `config_dir` said; `error` is `None`
    /// when it was read. `at_start`: the session shows the default machines.
    /// A damaged file is copied beside it.
    pub(crate) fn take(&mut self, config_dir: &Path, error: Option<&ReadError>, at_start: bool) {
        let (kind, reason, bytes) = match error {
            None | Some(ReadError::Missing(_)) => {
                self.problem = None;
                return;
            }
            Some(ReadError::Unopened(kind, reason)) => (*kind, reason, None),
            Some(ReadError::Damaged { reason, bytes }) => {
                (ProblemKind::Damaged, reason, Some(bytes))
            }
        };
        let before = self.problem.as_ref();
        let known = before.filter(|p| p.kind == kind);
        // The same damage as at the last read has its copy already.
        if known.is_some_and(|p| &p.reason == reason && p.kept.is_some()) {
            return;
        }
        let kept = bytes.filter(|b| !b.is_empty()).and_then(|bytes| {
            keep_copy(config_dir, bytes)
                .inspect_err(|e| eprintln!("warning: cannot keep a copy of {FILE_NAME}: {e}"))
                .ok()
        });
        let defaults = before.map_or(at_start, |p| p.defaults);
        let episode = match known {
            Some(p) => p.episode,
            None => {
                self.episodes += 1;
                self.episodes
            }
        };
        self.problem = Some(MachinesProblem {
            kind,
            reason: reason.clone(),
            kept,
            defaults,
            episode,
        });
    }
}

/// Copies the bytes of a damaged file to `machines.damaged-<date>.toml`
/// (with `-2`, `-3` and so on when that name is taken), unless a copy holds
/// them already, and returns the copy's name. No copy is ever replaced.
fn keep_copy(config_dir: &Path, bytes: &[u8]) -> io::Result<String> {
    for entry in std::fs::read_dir(config_dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(COPY_PREFIX) && std::fs::read(entry.path()).is_ok_and(|b| b == bytes) {
            return Ok(name);
        }
    }
    let date = jiff::ZonedDateTime::now().date();
    for n in 1..=100 {
        let name = if n == 1 {
            format!("{COPY_PREFIX}{date}.toml")
        } else {
            format!("{COPY_PREFIX}{date}-{n}.toml")
        };
        let file = std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(config_dir.join(&name));
        match file {
            Ok(mut f) => {
                f.write_all(bytes)?;
                f.sync_all()?;
                return Ok(name);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(
        "no free name for a copy of the damaged file",
    ))
}
