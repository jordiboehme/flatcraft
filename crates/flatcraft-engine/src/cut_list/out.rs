//! Pieces that are out in a job, noted in the entry's file, so that a crash
//! loses none of them.
//!
//! A click on "Cut together" takes its pieces off the entry at once. They come
//! back when the job is cancelled or fails, which only the process that has
//! the job can know. So the file says how many are out ([`Out`]) and in which
//! run of FlatCraft. The mark goes when the job ends. One of a run that is
//! gone ([`crate::locks::is_running`]) gives its pieces back
//! ([`super::give_back`]).

use std::collections::HashSet;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::{Entry, lock};
use crate::jobs::stored::cut_name;
use crate::locks::{self, RunLock};

/// What the person is told once about designs that came back this way.
pub const CLOSED: &str = "FlatCraft closed while this was being cut. Look at what is cut already before you cut it once more.";

/// More runs of FlatCraft than ever have pieces of one design out at once.
const MOST: usize = 32;

/// Pieces of an entry that one run of FlatCraft has in jobs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Out {
    /// The run ([`RunLock`]).
    pub run: String,
    /// How many come back when that run is gone. 0: none, but something of
    /// it may be cut, so the person looks first.
    pub pieces: u32,
}

/// Brings marks within their limits, as [`Entry::tidy`] does the rest.
pub(super) fn tidy(out: &mut Vec<Out>) {
    out.truncate(MOST);
    for o in out {
        cut_name(&mut o.run);
        o.pieces = o.pieces.min(super::sheet::MAX_PIECES);
    }
}

/// This run of FlatCraft, once it has pieces out. The clones of a list share
/// it.
#[derive(Debug, Clone, Default)]
pub(super) struct Run(Arc<Mutex<Option<RunLock>>>);

impl Run {
    /// Its id, if it has one yet.
    pub fn id(&self) -> Option<String> {
        lock(&self.0).as_ref().map(|run| run.id.clone())
    }

    /// Its id; made now, if it has none.
    pub fn start(&self, config_dir: &Path) -> io::Result<String> {
        let mut run = lock(&self.0);
        if run.is_none() {
            *run = Some(RunLock::take(config_dir)?);
        }
        run.as_ref()
            .map(|run| run.id.clone())
            .ok_or_else(|| io::ErrorKind::Other.into())
    }

    /// This run is over: the marks that are left are those of a run that is
    /// gone.
    pub fn end(&self) {
        *lock(&self.0) = None;
    }
}

impl Entry {
    /// The runs besides `own` that are named here.
    pub(super) fn other_runs<'a>(&'a self, own: Option<&'a str>) -> impl Iterator<Item = &'a str> {
        let runs = self.out.iter().map(|o| o.run.as_str());
        runs.filter(move |run| Some(*run) != own)
    }

    /// The entry with the pieces back that the runs `gone` had out; `None`
    /// when they had nothing of it.
    pub(super) fn given_back(&self, gone: &HashSet<String>) -> Option<Self> {
        let is_gone = |o: &&Out| gone.contains(&o.run);
        if !self.out.iter().any(|o| is_gone(&o)) {
            return None;
        }
        let pieces: u32 = self.out.iter().filter(is_gone).map(|o| o.pieces).sum();
        let mut e = self.clone();
        e.out.retain(|o| !gone.contains(&o.run));
        if pieces > 0 {
            // As a job that was cancelled gives them back
            // ([`super::ticks::Ticks::ended`]).
            let left = e.left.unwrap_or(0) + pieces;
            e.left = Some(left).filter(|left| *left < e.count);
        }
        Some(e)
    }
}

/// Those of the runs named in `entries`, besides `own`, that are gone.
pub(super) fn gone<'a>(
    config_dir: &Path,
    entries: impl IntoIterator<Item = &'a Entry>,
    own: Option<&str>,
) -> HashSet<String> {
    let runs = entries.into_iter().flat_map(|e| e.other_runs(own));
    let runs: HashSet<&str> = runs.collect();
    let gone = runs
        .into_iter()
        .filter(|run| !locks::is_running(config_dir, run));
    gone.map(str::to_string).collect()
}
