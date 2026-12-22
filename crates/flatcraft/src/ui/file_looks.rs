//! Whether project files are there, asked on threads of their own. A
//! drive that hangs holds the thread of its own file and never the window
//! or another file's answer. Jobs and the Journal's details ask here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Whether a file is there (`Path::exists`, or a test's stand-in).
pub type There = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// Whether a file is there, or the thread that looks.
enum Look {
    Asked(Receiver<bool>),
    Said(bool),
}

/// The files asked for and what the disk said.
#[derive(Default)]
pub(crate) struct FileLooks {
    files: HashMap<PathBuf, Look>,
}

impl FileLooks {
    /// A thread still looks.
    pub fn looking(&self) -> bool {
        self.files.values().any(|t| matches!(t, Look::Asked(_)))
    }

    /// Whether `file` is there; `None` until the disk said so.
    pub fn there(&self, file: &Path) -> Option<bool> {
        match self.files.get(file)? {
            Look::Asked(_) => None,
            Look::Said(there) => Some(*there),
        }
    }

    /// Takes what the disk said since. A look that crashed found nothing.
    pub fn take(&mut self) {
        for t in self.files.values_mut() {
            if let Look::Asked(rx) = t {
                match rx.try_recv() {
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => *t = Look::Said(false),
                    Ok(there) => *t = Look::Said(there),
                }
            }
        }
    }

    /// Asks with `there` whether `file` is there, once until its answer is
    /// dropped.
    pub fn ask(&mut self, file: &Path, there: &There, ctx: &egui::Context) {
        if self.files.contains_key(file) {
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
            self.files.insert(file.to_path_buf(), Look::Asked(rx));
        }
    }

    /// Drops the answer about `file`, so it is asked again. A look that
    /// still runs stays: a disk that hangs gets no second one.
    pub fn forget(&mut self, file: &Path) {
        if self.there(file).is_some() {
            self.files.remove(file);
        }
    }

    /// Drops every answer; the looks that still run stay.
    pub fn forget_all(&mut self) {
        self.files.retain(|_, t| matches!(t, Look::Asked(_)));
    }
}
