//! The check of a picked file, on a thread of its own ([`own::import`]).
//! Several files are checked one after the other.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use flatcraft_engine::handwriting::own::{
    self, Control, Imported, Measure, Model, NotImported, Pick,
};
use flatcraft_engine::prefs::HandwritingPrefs;

use super::samples::LOOK;

/// The thread that checks a file.
const CHECKER: &str = "flatcraft-handwriting-check";

/// What a check came to.
pub(super) type End = Result<Imported, NotImported>;

/// A file being checked. Dropping it stops the check, which leaves nothing
/// then, also when it had just ended.
pub(super) struct Check {
    control: Arc<Control>,
    config_dir: PathBuf,
    /// `None` once the end is taken.
    rx: Option<Receiver<End>>,
    pub(super) pick: Pick,
}

impl Drop for Check {
    fn drop(&mut self) {
        self.control.cancel();
        let Some(rx) = self.rx.take() else {
            return;
        };
        let config_dir = std::mem::take(&mut self.config_dir);
        beside(move || {
            if let Ok(Ok(end)) = rx.recv() {
                drop(end);
                own::sweep(&config_dir);
            }
        });
    }
}

impl Check {
    /// Starts to check `pick` for the list `known`.
    ///
    /// # Errors
    ///
    /// There is no thread for it.
    pub(super) fn start(
        ctx: &egui::Context,
        config_dir: &Path,
        built_in: Option<PathBuf>,
        pick: Pick,
        known: HandwritingPrefs,
        measure: Option<Arc<Measure>>,
    ) -> Result<Self, String> {
        let control = Arc::new(Control::new());
        let (tx, rx) = mpsc::channel();
        let measure = measure.unwrap_or_else(|| Arc::new(Model::measured));
        let (ctx, stop, work) = (ctx.clone(), Arc::clone(&control), pick.clone());
        let folder = config_dir.to_path_buf();
        let spawned = std::thread::Builder::new()
            .name(CHECKER.into())
            .spawn(move || {
                let built_in = built_in.as_deref();
                let r = own::import_measured(&folder, built_in, &work, &known, &stop, &*measure);
                let _ = tx.send(r);
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => Ok(Self {
                control,
                config_dir: config_dir.to_path_buf(),
                rx: Some(rx),
                pick,
            }),
            Err(e) => Err(format!(
                "FlatCraft could not start to check the file: {e}. The list stays as it is."
            )),
        }
    }

    /// How far it is, from 0 to 1.
    pub(super) fn progress(&self) -> f32 {
        self.control.progress() as f32
    }

    /// The name of the file it checks, for the person.
    pub(super) fn file(&self) -> String {
        let (Pick::Writer(file) | Pick::Pair { reader: file, .. }) = &self.pick;
        file_name(file)
    }

    /// What it came to, once: `None` while it runs.
    pub(super) fn end(&mut self, ctx: &egui::Context) -> Option<End> {
        let end = match self.rx.as_ref()?.try_recv() {
            Ok(end) => end,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(LOOK);
                return None;
            }
            Err(TryRecvError::Disconnected) => Err(NotImported::Refused(
                "FlatCraft hit an internal error. The list stays as it is.".into(),
            )),
        };
        self.rx = None;
        Some(end)
    }
}

pub(super) fn file_name(file: &Path) -> String {
    let name = file.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

/// Deletes the models nobody needs any more, on a thread of its own.
/// See [`own::sweep`].
pub(crate) fn sweep(config_dir: PathBuf) {
    beside(move || own::sweep(&config_dir));
}

fn beside(work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("handwriting models".into())
        .spawn(work);
    if let Err(e) = spawned {
        eprintln!("warning: cannot clean up the handwriting models: {e}");
    }
}
