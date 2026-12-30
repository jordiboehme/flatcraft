//! "Save as file..." in the window: the item of the Send menu (and of an
//! older job), and the note after it.
//!
//! The job is taken at the click and never changes after it. It is planned
//! on a thread of its own, then the system dialog asks where to put it (with
//! a name that says what to load), and a second thread writes it
//! ([`flatcraft_engine::save_file`]). The window waits for no disk.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use flatcraft_device::{PlotterProfile, TransportSpec};
use flatcraft_engine::CommandError;
use flatcraft_engine::job::sanitize_name;
use flatcraft_engine::jobs::FrozenJob;
use flatcraft_engine::save_file::{self, Saved, Taken};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::unlocked;

use flatcraft_mcp::SharedSession;

use super::files::{FileRequest, filter};
use super::jobs::together::not_done;
use super::toasts::{Toast, ToastAction};
use super::{FlatCraftApp, lock, person_text};

// ---------------------------------------------------------------- texts

/// The item of the Send menu, and the button of an older job.
pub const ITEM: &str = "Save as file...";
/// Its card in the Send menu.
pub const CARD: &str = "Saves what FlatCraft would send to this plotter as a file, for example for a USB stick. Nothing is cut now.\nThe blade offset and your preset are already in it.";
/// The card of [`ITEM`] under an older job in Jobs.
pub const OLD_CARD: &str = "Saves this job as a file, exactly as it was then. Nothing is cut now.";
/// What the card adds for a plotter that is not known to cut such a file.
pub const NOT_EVERY_PLOTTER: &str =
    "Not every plotter reads this file from a stick. Try a small one first.";
/// The same for a Silhouette: its makers only name their own Studio files
/// (`docs/plotter-support.md`).
pub const SILHOUETTE_UNKNOWN: &str =
    "I do not know yet whether a Silhouette reads this file from a stick. Try a small one first.";
/// The title of the note after one file.
pub const SAVED: &str = "Saved as file";

/// The title of the note after several files.
pub fn saved_files(n: usize) -> String {
    format!("Saved {n} files")
}

/// What the note adds when the job could not be kept to run again.
pub const NOT_KEPT: &str = "FlatCraft could not keep the data to run this job again from Jobs.";

/// Why the item is dimmed while a file is written.
pub const SAVING_FILE: &str =
    "FlatCraft is still saving a file. This is ready again when that is done.";

/// The note while a quit waits for the files being written.
pub const QUIT_SAVING: &str =
    "Still saving. FlatCraft quits once that is done, in 10 seconds at most.";

/// The title of the dialog for one file, and for one file per step.
const DIALOG: &str = "Save as file";
const DIALOG_STEPS: &str = "Save as files, one for each step";

/// The card of an item that saves a job of a plotter with `profile`,
/// starting with `card`.
pub fn card_of(card: &str, profile: Option<&PlotterProfile>) -> String {
    match profile.and_then(stick_note) {
        Some(note) => crate::ui::groups::with_note(card, &format!(" {note}")),
        None => card.to_string(),
    }
}

/// What to say of the stick for a plotter; nothing for a Jinka, where a
/// tester cuts `.plt` files of another program from one (issue 76), and for
/// a machine that saves none.
fn stick_note(profile: &PlotterProfile) -> Option<&'static str> {
    if !matches!(profile.transport, TransportSpec::Usb { .. }) {
        return None;
    }
    match profile.vendor.as_str() {
        "Jinka" => None,
        "Silhouette" => Some(SILHOUETTE_UNKNOWN),
        _ => Some(NOT_EVERY_PLOTTER),
    }
}

/// How long a quit waits for a disk that does not finish a file.
pub const QUIT_SAVE_WAIT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------- the work

/// A job that is ready for the dialog.
struct Ready {
    job: FrozenJob,
    request: FileRequest,
    still: Option<Still>,
}

/// Whether the job may still be saved, or why not. Quick: it is asked under
/// the session lock.
pub(crate) type Still = Box<dyn Fn(&Session) -> Result<(), CommandError> + Send>;

fn ask(session: &SharedSession, still: Option<&Still>) -> Result<(), CommandError> {
    let Some(still) = still else {
        return Ok(());
    };
    let mut s = lock(session);
    s.follow_machines();
    still(&s)
}

/// What was written.
struct Written {
    job: FrozenJob,
    saved: Saved,
}

enum Running {
    /// The job is planned, and the dialog's folder looked at.
    Planning(Receiver<Result<Ready, CommandError>>),
    Writing(Receiver<Result<Written, CommandError>>),
}

/// The file that is being made and written; one at a time.
#[derive(Default)]
pub struct FileSave {
    running: Option<Running>,
    /// A quit waits for the files being written, until then at the latest.
    quit_by: Option<Instant>,
    /// How many jobs were saved as files since FlatCraft started.
    pub saved: u64,
}

impl FileSave {
    /// Whether a quit waits for them: it goes on by itself.
    pub fn quitting(&self) -> bool {
        self.quit_by.is_some()
    }

    /// Whether files are being written: a quit waits for that.
    pub fn writing(&self) -> bool {
        matches!(self.running, Some(Running::Writing(_)))
    }

    /// Whether a job is planned or written.
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }
}

/// Runs `work` on a thread of its own; its answer comes by channel, with a
/// repaint.
fn spawn<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce() -> Result<T, CommandError> + Send + 'static,
) -> std::io::Result<Receiver<Result<T, CommandError>>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("flatcraft-save-file".into())
        .spawn(move || {
            let answer = catch_unwind(AssertUnwindSafe(work));
            let _ = tx.send(answer.unwrap_or_else(|_| Err(internal())));
            ctx.request_repaint();
        })?;
    Ok(rx)
}

fn internal() -> CommandError {
    CommandError::Failed("FlatCraft hit an internal error, so no file was saved.".into())
}

/// What the dialog asks for: a folder where the last file of the machine
/// went (`last`), else the project's, whichever is still there, and a name
/// that says what to load. With several steps the name is the start of the
/// names, which the steps complete. It looks at the disk, so call it off the
/// window's thread.
fn request(job: &FrozenJob, last: Option<PathBuf>) -> FileRequest {
    let project = job.path.as_deref();
    let folder = [last, project.and_then(Path::parent).map(Path::to_path_buf)]
        .into_iter()
        .flatten()
        .find(|f| f.is_dir());
    let stem = project
        .and_then(Path::file_stem)
        .map_or_else(|| job.name.clone(), |s| s.to_string_lossy().into_owned());
    let ending = save_file::extension(job);
    let (title, name) = match job.steps.len() {
        1 => (DIALOG, save_file::file_names(job, &stem).remove(0)),
        _ => (DIALOG_STEPS, format!("{}.{ending}", sanitize_name(&stem))),
    };
    FileRequest {
        title: title.into(),
        filters: vec![filter("Plotter file", &[ending])],
        file_name: Some(name),
        directory: folder,
    }
}

/// Most warnings of a job the note spells out.
const WARNINGS_SAID: usize = 2;

/// What the `files` do not hold, and what to watch out for: the steps left
/// out and the warnings of the job.
fn missing(job: &FrozenJob, files: usize) -> Vec<String> {
    let in_what = if files == 1 { "file" } else { "files" };
    let mut lines: Vec<String> = job
        .left_out
        .iter()
        .map(|step| format!("{step} is not in the {in_what}: nothing to cut."))
        .collect();
    let mut warnings: Vec<&String> = Vec::new();
    for w in job.steps.iter().flat_map(|s| &s.summary.warnings) {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    }
    let more = warnings.len().saturating_sub(WARNINGS_SAID);
    lines.extend(warnings.into_iter().take(WARNINGS_SAID).cloned());
    match more {
        0 => {}
        1 => lines.push("And 1 more warning.".into()),
        n => lines.push(format!("And {n} more warnings.")),
    }
    lines
}

/// The note after `saved`: what was saved, which files go on the same
/// sheet, and what did not work. It stays until the person closes it. With
/// `blade`, the line about a blade nobody named and the way to it, the note
/// itself shows the file.
fn note(job: &FrozenJob, saved: &Saved, blade: Option<(String, ToastAction)>) -> Toast {
    let first = &saved.files[0];
    let mut lines = Vec::new();
    let title = match saved.files.len() {
        1 => {
            let name = first.file_name().unwrap_or(first.as_os_str());
            lines.push(name.to_string_lossy().into_owned());
            SAVED.to_string()
        }
        n => saved_files(n),
    };
    lines.extend(save_file::sheet_notes(job, &saved.same_sheet));
    lines.extend(missing(job, saved.files.len()));
    if saved.not_stored.is_some() {
        lines.push(NOT_KEPT.to_string());
    }
    lines.extend(saved.design_not_kept.clone());
    let (line, set_blade) = blade.unzip();
    lines.extend(line);
    let mut toast = match &saved.log_error {
        Some(e) => {
            lines.push(e.clone());
            Toast::warning(title)
        }
        None => Toast::success(title),
    };
    if !lines.is_empty() {
        toast = toast.with_detail(lines.join("\n"));
    }
    match set_blade {
        Some(set) => toast.with_action(set).with_reveal(first.clone()),
        None => toast.with_action(ToastAction::ShowFile {
            file: first.clone(),
            card: super::toasts::SHOW_SAVED_CARD.to_string(),
        }),
    }
}

impl FlatCraftApp {
    /// "Save as file..." of the design `doc_id` for the plotter
    /// `plotter_id` (else the one it has now): the job is the one a send
    /// would take at this click. Nothing is sent, queued or saved to the
    /// project.
    pub(crate) fn save_as_file(
        &mut self,
        ctx: &egui::Context,
        doc_id: u64,
        plotter_id: Option<String>,
    ) {
        // The second click of a double click.
        if self.file_save.busy() {
            return;
        }
        let plotter_id = plotter_id.or_else(|| {
            let s = lock(&self.session);
            let i = s.doc_index(doc_id).ok()?;
            Some(s.docs[i].document.job.plotter_id.clone())
        });
        let Some(plotter_id) = plotter_id else {
            return;
        };
        let planned = self.ui.cut.planned(doc_id);
        self.keep_designs();
        let machine = self.goes_to_machine(doc_id);
        let click = unlocked::window_file_click(
            &self.session,
            doc_id,
            &plotter_id,
            machine.as_deref(),
            planned,
        );
        match click {
            Ok((click, planned)) => {
                let last = click.machine().job_files.clone();
                self.plan_file(ctx, None, move || {
                    let job = click.freeze(planned)?.into_job();
                    Ok((job, last))
                });
            }
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// [`Self::save_old_job`], for tests.
    #[doc(hidden)]
    pub fn save_old_job_now(&mut self, ctx: &egui::Context, entry: String, step: Option<usize>) {
        self.save_old_job(ctx, entry, step);
    }

    /// "Save as file..." of the older job of the journal's `entry`, or of its
    /// `step` alone: the bytes of then ([`save_file::stored`]).
    pub(crate) fn save_old_job(&mut self, ctx: &egui::Context, entry: String, step: Option<usize>) {
        if self.file_save.busy() {
            return;
        }
        let session = std::sync::Arc::clone(&self.session);
        let config_dir = lock(&self.session).config_dir.clone();
        self.plan_file(ctx, None, move || {
            let mut job = save_file::stored(&config_dir, &entry)?;
            if let Some(step) = step {
                job = save_file::step_of(&job, step)?;
            }
            let last = lock(&session)
                .machines
                .get(&job.machine)
                .and_then(|m| m.job_files.clone());
            Ok((job, last))
        });
    }

    /// Makes the job with `make` (with the folder of its machine's last
    /// file) on a thread, for the dialog. `still` is asked before the dialog
    /// and again right before the file is written.
    pub(crate) fn plan_file(
        &mut self,
        ctx: &egui::Context,
        still: Option<Still>,
        make: impl FnOnce() -> Result<(FrozenJob, Option<PathBuf>), CommandError> + Send + 'static,
    ) {
        let session = std::sync::Arc::clone(&self.session);
        let started = spawn(ctx, move || {
            let (job, last) = make()?;
            ask(&session, still.as_ref())?;
            let request = request(&job, last);
            Ok(Ready {
                job,
                request,
                still,
            })
        });
        match started {
            Ok(rx) => self.file_save.running = Some(Running::Planning(rx)),
            Err(e) => self.toast(Toast::error(format!("No file was saved: {e}."))),
        }
    }

    /// Takes what the threads of "Save as file..." answered: opens the
    /// dialog for a job that is ready, and shows the note once it is
    /// written. Never call it while holding the session lock.
    pub(crate) fn pump_save_file(&mut self, ctx: &egui::Context) {
        fn take<T>(rx: &Receiver<Result<T, CommandError>>) -> Option<Result<T, CommandError>> {
            match rx.try_recv() {
                Ok(answer) => Some(answer),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err(internal())),
            }
        }
        match &self.file_save.running {
            None => {}
            Some(Running::Planning(rx)) => {
                let Some(answer) = take(rx) else { return };
                self.file_save.running = None;
                match answer {
                    Ok(ready) => self.ask_and_write(ctx, ready),
                    Err(e) => self.toast(not_done(&e)),
                }
            }
            Some(Running::Writing(rx)) => {
                let Some(answer) = take(rx) else { return };
                self.file_save.running = None;
                // A write that failed keeps the window: the person has to
                // know.
                let quit = self.file_save.quit_by.take().is_some();
                match answer {
                    Ok(w) => {
                        self.file_save.saved += 1;
                        let blade = self.saved_passed_by(&w.job);
                        self.toast(note(&w.job, &w.saved, blade));
                        if quit {
                            self.close_window(ctx);
                        }
                    }
                    Err(e) => self.toast(not_done(&e)),
                }
            }
        }
    }

    /// Holds a quit back while files are written, for
    /// [`QUIT_SAVE_WAIT`] at most.
    pub(crate) fn hold_quit_for_file(&mut self) {
        if self.file_save.quit_by.is_none() {
            self.file_save.quit_by = Some((self.clock)() + QUIT_SAVE_WAIT);
            self.toast(Toast::info(QUIT_SAVING));
        }
    }

    /// Goes on with a held quit: once the files are written
    /// ([`Self::pump_save_file`]), or when a disk hangs for too long.
    /// Never waits in the frame.
    pub(crate) fn quit_when_saved(&mut self, ctx: &egui::Context) {
        if !self.file_save.quitting() {
            return;
        }
        self.pump_save_file(ctx);
        let Some(by) = self.file_save.quit_by else {
            return;
        };
        if (self.clock)() >= by {
            self.file_save.quit_by = None;
            self.close_now(ctx);
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// The system dialog, then the write. A cancel does nothing.
    fn ask_and_write(&mut self, ctx: &egui::Context, ready: Ready) {
        let Ready {
            job,
            request,
            still,
        } = ready;
        let Some(path) = self.files.save_file(&request) else {
            return;
        };
        let session = std::sync::Arc::clone(&self.session);
        let started = spawn(ctx, move || {
            // The hook of a test stands here: a disk that takes its time.
            let hook = lock(&session).unlocked_hook.clone();
            if let Some(hook) = hook {
                (hook.0)("job.save_file");
            }
            save_file::check_path(&path)?;
            ask(&session, still.as_ref())?;
            // The dialog asked about the name it gave back, and only that
            // one is replaced.
            let saved = save_file::save(&session, &job, &path, Taken::Replace, Origin::User)?;
            Ok(Written { job, saved })
        });
        match started {
            Ok(rx) => self.file_save.running = Some(Running::Writing(rx)),
            Err(e) => self.toast(Toast::error(format!("No file was saved: {e}."))),
        }
    }
}
