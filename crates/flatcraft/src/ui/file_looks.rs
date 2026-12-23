//! Whether project files are there, asked on threads of their own. A
//! drive that hangs holds the thread of its own file and never the window
//! or another file's answer. Jobs and the Journal's details ask here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Whether a file is there (`Path::exists`, or a test's stand-in).
pub type There = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// How many threads look at most: holding Down over many jobs on a dead
/// drive leaves a few behind, not one for each job.
const AT_ONCE: usize = 8;

/// What is known of a file.
#[derive(Default)]
struct Look {
    /// What the disk said last.
    said: Option<bool>,
    /// The thread that looks.
    asked: Option<Receiver<bool>>,
    /// Ask again, `said` counts until then.
    stale: bool,
}

/// The files asked for and what the disk said.
#[derive(Default)]
pub(crate) struct FileLooks {
    files: HashMap<PathBuf, Look>,
}

impl FileLooks {
    /// How many threads still look.
    fn running(&self) -> usize {
        self.files.values().filter(|l| l.asked.is_some()).count()
    }

    /// A thread still looks.
    pub fn looking(&self) -> bool {
        self.running() > 0
    }

    /// Whether `file` is there; `None` until the disk said so.
    pub fn there(&self, file: &Path) -> Option<bool> {
        self.files.get(file)?.said
    }

    /// Takes what the disk said since. A look that crashed found nothing.
    pub fn take(&mut self) {
        for l in self.files.values_mut() {
            let said = match l.asked.as_ref().map(Receiver::try_recv) {
                None | Some(Err(TryRecvError::Empty)) => continue,
                Some(Err(TryRecvError::Disconnected)) => false,
                Some(Ok(there)) => there,
            };
            l.said = Some(said);
            l.asked = None;
        }
    }

    /// Asks with `there` whether `file` is there, unless that is known or
    /// being asked. While [`AT_ONCE`] threads look nothing is asked: call it
    /// in every frame that needs the answer. A thread that ends draws one.
    pub fn ask(&mut self, file: &Path, there: &There, ctx: &egui::Context) {
        let known = |l: &Look| l.asked.is_some() || (l.said.is_some() && !l.stale);
        if self.files.get(file).is_some_and(known) || self.running() >= AT_ONCE {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let (there, of, ctx) = (Arc::clone(there), file.to_path_buf(), ctx.clone());
        let started = std::thread::Builder::new()
            .name("flatcraft-project-file".into())
            .spawn(move || {
                let _ = tx.send(there(&of));
                ctx.request_repaint();
            });
        if started.is_ok() {
            let l = self.files.entry(file.to_path_buf()).or_default();
            l.asked = Some(rx);
            l.stale = false;
        }
    }

    /// The answer about `file` may be old: the next [`Self::ask`] asks
    /// again, and it counts until then. A look that still runs stays: a
    /// disk that hangs gets no second one.
    pub fn stale(&mut self, file: &Path) {
        if let Some(l) = self.files.get_mut(file) {
            l.stale = true;
        }
    }

    /// Drops the answer about `file`, so nobody acts on it before it is
    /// asked again. A look that still runs stays.
    pub fn forget(&mut self, file: &Path) {
        if self.files.get(file).is_some_and(|l| l.asked.is_none()) {
            self.files.remove(file);
        }
    }

    /// Drops every answer; the looks that still run stay.
    pub fn forget_all(&mut self) {
        self.files.retain(|_, l| l.asked.is_some());
    }
}
