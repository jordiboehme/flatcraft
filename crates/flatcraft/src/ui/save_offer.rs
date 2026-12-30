//! The save offer at send, in the window: the area that the start check
//! (`Where::Knife`) and a send to a file machine (`Where::File`) show for
//! a design without a file (a tick box, a name and a folder) or with
//! unsaved changes (three choices), and the [`Saver`], which writes the
//! design on a thread of its own so the window never waits for the disk.
//!
//! The engine does the saving ([`flatcraft_engine::save_offer`]); this
//! module only collects what the person picked and runs it off the UI
//! thread, one save at a time.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{RichText, Ui};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::CheckReason;
use flatcraft_engine::save_offer::{SaveTarget, copy_name, free_path, name_problem};
use flatcraft_engine::session::CommandError;
use flatcraft_mcp::SharedSession;

use super::groups::card;
use super::inspector::blocks::{Tone, tone_card};
use super::metrics;
use super::settings::{painted_label, set_name};
use super::theme::Tokens;

/// The tick box of a design without a file, in the start check.
pub const TICK_KNIFE: &str = "Save the project before the job starts";
/// The tick box of a design without a file, at a send to a file machine.
pub const TICK_FILE: &str = "Save the project before sending";
/// The hover card of the tick box.
pub const TICK_CARD: &str = "Saves the design as a FlatCraft project before the job starts, so the journal can open it again.\nGood when you want to make this once more. Untick it to send without saving. A save point before the boss fight.";
/// The name field.
pub const NAME: &str = "File name";
/// The hover card of the name field.
pub const NAME_CARD: &str = "The name of the project file. FlatCraft adds .flatcraft at the end, and it never writes over a file.\nIf the folder already has a file with this name, FlatCraft adds 2, 3 and so on.";
/// The folder line.
pub const FOLDER: &str = "Folder";
/// The folder line before a folder was picked.
pub const FOLDER_NONE: &str = "No folder yet";
/// The hover card of the folder line.
pub const FOLDER_CARD: &str = "Where the project file goes. FlatCraft starts with the folder you last saved a project in. Pick another one any time.";
/// The button that opens the folder picker.
pub const PICK_FOLDER: &str = "Pick a folder...";
/// The hover card of [`PICK_FOLDER`].
pub const PICK_FOLDER_CARD: &str = "Opens a window where you pick the folder for the project file. You can make a new folder there too.";
/// The title of the folder picker.
pub const PICKER_TITLE: &str = "Pick a folder for the project";
/// The heading of a design with unsaved changes.
pub const CHANGES: &str = "This design has unsaved changes";
/// The hover card of [`CHANGES`].
pub const CHANGES_CARD: &str = "You changed the design since you last saved it. Pick what happens to the file before the job starts.\nThe file on disk does not match what you are about to send.";
/// The first choice: over the design's own file.
pub const SAVE_CHANGES: &str = "Save the changes";
/// The hover card of [`SAVE_CHANGES`].
pub const SAVE_CHANGES_CARD: &str = "Writes your changes into the design's file before the job starts, just like Save. The journal then points to a file that matches this job.";
/// The second choice: a new file.
pub const SAVE_COPY: &str = "Save as a new file, keep the old one";
/// The hover card of [`SAVE_COPY`].
pub const SAVE_COPY_CARD: &str = "Writes your changes into a new file and leaves the old file as it was.\nFrom now on you work in the new file, and the journal points to it.";
/// The third choice: no save.
pub const DONT_SAVE: &str = "Don't save";
/// The hover card of [`DONT_SAVE`].
pub const DONT_SAVE_CARD: &str = "Starts the job and leaves the file as it is.\nThe journal still points to the file, but it notes that the file may differ from what was sent.";
/// The heading of the note for a design that changed after Send.
pub const CHANGED_HEADING: &str = "The design changed after Send";
/// The note for a design that changed after Send.
pub const CHANGED_TEXT: &str = "This job was made from the design as it was when you pressed Send, so saving now would write something else. It goes without saving. To keep a matching file, press Not now, save, and send again.";
/// The line while the save runs.
pub const SAVING: &str = "Saving the design...";
/// Why the start button waits while the save runs.
pub const SAVING_WHY: &str =
    "Saving the design first. The job starts by itself when the file is written.";
/// Why Send waits while the save runs.
pub const SAVING_FIRST: &str = "Saving the design first. Send is back when the file is written.";
/// Why the area waits for the save of another design.
pub const SAVE_BUSY: &str =
    "FlatCraft is still saving another design. This one is ready again when that file is written.";
/// No folder for a new file, in the start check.
pub const NO_FOLDER_KNIFE: &str =
    "Pick a folder for the project first, or untick Save the project before the job starts.";
/// No folder for a new file, at a send to a file machine.
pub const NO_FOLDER_FILE: &str =
    "Pick a folder for the project first, or untick Save the project before sending.";
/// After a failed save of a design with changes, in the start check.
pub const WAY_OUT_KNIFE_CHANGES: &str = "Nothing started. Pick Don't save to start without saving.";
/// After a failed save of a design without a file, in the start check.
pub const WAY_OUT_KNIFE_NEW: &str =
    "Nothing started. Untick Save the project before the job starts to start without saving.";
/// After a failed save of a design with changes, at a send.
pub const WAY_OUT_FILE_CHANGES: &str = "Nothing was sent. Pick Don't save to send without saving.";
/// After a failed save of a design without a file, at a send.
pub const WAY_OUT_FILE_NEW: &str =
    "Nothing was sent. Untick Save the project before sending to send without saving.";
/// Why the name and the folder are dimmed while the box is unticked, in
/// the start check.
pub const UNTICKED_KNIFE: &str = "Tick Save the project before the job starts to save the design.";
/// Why the name and the folder are dimmed while the box is unticked, at
/// a send.
pub const UNTICKED_FILE: &str = "Tick Save the project before sending to save the design.";
/// Why the copy's name is dimmed while another choice is picked.
pub const COPY_NOT_PICKED: &str = "Pick Save as a new file, keep the old one to name the new file.";
/// A save worker that died without an answer.
pub const SAVE_LOST: &str = concat!(
    "FlatCraft hit an internal error while saving the design. The file may have been written. ",
    flatcraft_engine::report_issue!()
);

/// "Saves as <file>": the line under the name field.
pub fn saves_as(file: &str) -> String {
    format!("Saves as {file}")
}

/// The folder line's text: the folder's own name ("Projects"), or the
/// whole path when it has none (a drive's root).
pub fn folder_name(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The card of the folder line once a folder is picked: the whole path,
/// and how to change it.
pub fn saves_into(folder: &Path) -> String {
    format!(
        "Saves into {}. {PICK_FOLDER} to change it.",
        crate::ui::groups::kept(&folder.display().to_string())
    )
}

/// "Could not save the design: <why>. <way_out>". A `why` that ends in a
/// full stop keeps only that one; an empty `way_out` ends after `why`.
pub fn save_failed(why: &str, way_out: &str) -> String {
    let why = why.trim_end();
    let why = why.strip_suffix('.').unwrap_or(why);
    format!("Could not save the design: {why}. {way_out}")
        .trim_end()
        .to_string()
}

/// The `why` of [`save_failed`] for a save that ended in `e`: the
/// person's text of [`super::person_text`], and for `Failed` its message
/// alone, so it never reads "Could not save the design: Failed: ...".
pub fn save_why(e: &CommandError) -> String {
    match e {
        CommandError::Failed(m) => m.clone(),
        other => super::person_text(other),
    }
}

/// The local day of `now` in `tz`, for the copy's name. A time outside
/// what jiff can hold (far before year -9999 or after 9999, so a clock
/// gone wrong) counts as 1970-01-01 UTC, the Unix epoch, so the copy
/// still gets a name.
pub fn today(now: std::time::SystemTime, tz: &jiff::tz::TimeZone) -> jiff::civil::Date {
    let at = jiff::Timestamp::try_from(now).unwrap_or(jiff::Timestamp::UNIX_EPOCH);
    tz.to_datetime(at).date()
}

/// Where the area is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Where {
    /// The start check: the job starts after the save.
    Knife,
    /// Above Send to a file machine: the file is written after the save.
    File,
}

/// What happens to a design with unsaved changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    SaveChanges,
    SaveCopy,
    DontSave,
}

/// What the person picked in the area.
#[derive(Debug, Clone)]
pub struct OfferState {
    /// `None`: no file at the click. `Some`: the file with unsaved changes.
    pub file: Option<PathBuf>,
    /// No file: "Save the project before ..." (default true).
    pub tick: bool,
    /// Changes: default [`Choice::SaveChanges`].
    pub choice: Choice,
    /// No file: the tab name; changes: [`copy_name`] of the file's stem and today.
    pub name: String,
    /// No file: the last save folder if it is a folder; changes: the file's folder.
    pub folder: Option<PathBuf>,
    /// The last failed save, shown in the area.
    pub error: Option<String>,
    /// A save of this area runs.
    pub saving: bool,
    pick_asked: bool,
    /// The file name under the name field, for the name and folder it was
    /// worked out for: the folder is read only when one of them changes.
    shown: Option<(String, Option<PathBuf>, String)>,
}

impl OfferState {
    /// A design without a file, named `name` (its tab name), to go into
    /// `folder` (the last save folder; dropped when it is no folder now).
    pub fn no_file(name: String, folder: Option<PathBuf>) -> Self {
        Self {
            file: None,
            tick: true,
            choice: Choice::SaveChanges,
            name,
            folder: folder.filter(|f| f.is_dir()),
            error: None,
            saving: false,
            pick_asked: false,
            shown: None,
        }
    }

    /// A design with unsaved changes in `file`; the copy is named after
    /// it and `today`, in its folder.
    pub fn changes(file: PathBuf, today: jiff::civil::Date) -> Self {
        let stem = file
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            tick: true,
            choice: Choice::SaveChanges,
            name: copy_name(&stem, today),
            folder: file.parent().map(Path::to_path_buf),
            file: Some(file),
            error: None,
            saving: false,
            pick_asked: false,
            shown: None,
        }
    }

    /// What Start or Send saves; `None` for Don't save or an unticked box.
    /// Check [`OfferState::blocked`] first: a ticked box without a folder
    /// is `None` too, and must hold Start or Send back instead.
    pub fn target(&self) -> Option<SaveTarget> {
        let new_file = || {
            self.folder.as_ref().map(|folder| SaveTarget::NewFile {
                folder: folder.clone(),
                name: self.name.clone(),
            })
        };
        match (&self.file, self.choice) {
            (None, _) if self.tick => new_file(),
            (None, _) => None,
            (Some(_), Choice::SaveChanges) => Some(SaveTarget::Over),
            (Some(_), Choice::SaveCopy) => new_file(),
            (Some(_), Choice::DontSave) => None,
        }
    }

    /// Why the area holds Start (`Where::Knife`) or Send (`Where::File`) back.
    pub fn blocked(&self, at: Where) -> Option<&'static str> {
        if self.saving {
            return Some(match at {
                Where::Knife => SAVING_WHY,
                Where::File => SAVING_FIRST,
            });
        }
        match (&self.file, self.choice) {
            (None, _) if self.tick => name_problem(&self.name).or_else(|| {
                self.folder.is_none().then_some(match at {
                    Where::Knife => NO_FOLDER_KNIFE,
                    Where::File => NO_FOLDER_FILE,
                })
            }),
            (Some(_), Choice::SaveCopy) => name_problem(&self.name),
            _ => None,
        }
    }

    /// True once after "Pick a folder..." was clicked.
    pub fn take_pick(&mut self) -> bool {
        std::mem::take(&mut self.pick_asked)
    }

    /// The file a new file would be written to, by name: worked out again
    /// only when the name or the folder changed.
    fn shown_file(&mut self) -> Option<String> {
        let folder = self.folder.clone()?;
        let fresh = matches!(&self.shown, Some((n, f, _)) if *n == self.name && f.as_ref() == Some(&folder));
        if !fresh {
            let file = free_path(&folder, &self.name)
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.shown = Some((self.name.clone(), Some(folder), file));
        }
        self.shown.as_ref().map(|(_, _, file)| file.clone())
    }
}

/// A label that only shows a hover card: never focused, never clicked.
fn hover_label(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).wrap().sense(egui::Sense::hover()))
}

/// A row: the painted `label` in a label column `label_w` wide, then
/// `value`.
fn row(ui: &mut Ui, label: &str, label_w: f32, value: impl FnOnce(&mut Ui)) {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(label_w, metrics::CONTROL),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_width(label_w);
                painted_label(ui, label);
            },
        );
        ui.vertical(value);
    });
}

/// The name field and the line under it: the file it saves as, or why
/// the name cannot be one. `reason`: why it is dimmed.
fn name_field(ui: &mut Ui, t: &Tokens, st: &mut OfferState, label_w: f32, reason: Option<&str>) {
    row(ui, NAME, label_w, |ui| {
        // The line under the field sits close to it.
        ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
        let width = ui.available_width();
        let r = ui.add_sized(
            [width, metrics::CONTROL],
            egui::TextEdit::singleline(&mut st.name).id_salt("save-offer-name"),
        );
        set_name(ui, &r, NAME);
        card(&r, NAME, NAME_CARD, reason, false);
        if let Some(problem) = name_problem(&st.name) {
            let r = hover_label(
                ui,
                RichText::new(problem)
                    .color(t.warn_text)
                    .font(metrics::secondary()),
            );
            card(&r, NAME, NAME_CARD, reason, false);
        } else if let Some(file) = st.shown_file() {
            let r = hover_label(
                ui,
                RichText::new(saves_as(&file))
                    .color(t.text_dim)
                    .font(metrics::secondary()),
            );
            card(&r, NAME, NAME_CARD, reason, false);
        }
    });
}

/// The folder line and its button: the folder by its own name, the whole
/// path in the card. `reason`: why it is dimmed.
fn folder_line(ui: &mut Ui, t: &Tokens, st: &mut OfferState, label_w: f32, reason: Option<&str>) {
    row(ui, FOLDER, label_w, |ui| {
        let (text, ink, about) = match &st.folder {
            Some(f) => (folder_name(f), t.text, saves_into(f)),
            None => (FOLDER_NONE.to_string(), t.text_dim, FOLDER_CARD.to_string()),
        };
        let r = hover_label(ui, RichText::new(text).color(ink));
        card(&r, FOLDER, &about, reason, false);
        let r = ui.button(PICK_FOLDER);
        card(&r, PICK_FOLDER, PICK_FOLDER_CARD, reason, false);
        if r.clicked() {
            st.pick_asked = true;
        }
    });
}

/// The area: the no-file block or the three choices, then the last
/// failed save. Everything is dimmed while its save runs. Its labels take
/// [`metrics::LABEL_MAX`], the tick box column of the start check.
pub fn area(ui: &mut Ui, t: &Tokens, st: &mut OfferState, at: Where) {
    area_with_labels(ui, t, st, at, metrics::LABEL_MAX);
}

/// [`area`] with a label column `label_w` wide (the Plan panel's fitted
/// column, so its values line up with Details).
pub fn area_with_labels(ui: &mut Ui, t: &Tokens, st: &mut OfferState, at: Where, label_w: f32) {
    ui.vertical(|ui| {
        // The panel's row rhythm (`metrics::ROW`).
        ui.spacing_mut().item_spacing.y = metrics::ROW_GAP;
        let saving = st.saving.then_some(match at {
            Where::Knife => SAVING_WHY,
            Where::File => SAVING_FIRST,
        });
        if let Some(why) = saving {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(metrics::ICON_COMPACT));
                let r = hover_label(ui, RichText::new(SAVING).color(t.text));
                card(&r, SAVING, why, None, false);
            });
        }
        ui.add_enabled_ui(saving.is_none(), |ui| {
            if st.file.is_none() {
                new_file_block(ui, t, st, at, label_w, saving);
            } else {
                changes_block(ui, t, st, label_w, saving);
            }
        });
        if let Some(error) = &st.error {
            tone_card(ui, t, None, None, error, &[], None, Tone::Warn, &[]);
        }
    });
}

/// A design without a file: the tick box, then the name and the folder.
fn new_file_block(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut OfferState,
    at: Where,
    label_w: f32,
    saving: Option<&'static str>,
) {
    let (tick, unticked) = match at {
        Where::Knife => (TICK_KNIFE, UNTICKED_KNIFE),
        Where::File => (TICK_FILE, UNTICKED_FILE),
    };
    let r = ui.checkbox(&mut st.tick, tick);
    card(&r, tick, TICK_CARD, saving, false);
    let reason = saving.or((!st.tick).then_some(unticked));
    let on = st.tick;
    ui.add_enabled_ui(on, |ui| {
        name_field(ui, t, st, label_w, reason);
        folder_line(ui, t, st, label_w, reason);
    });
}

/// A design with unsaved changes: the heading, then the three choices;
/// the copy's name under the second one.
fn changes_block(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut OfferState,
    label_w: f32,
    saving: Option<&'static str>,
) {
    let r = hover_label(
        ui,
        RichText::new(CHANGES)
            .font(metrics::section_title())
            .color(t.text),
    );
    card(&r, CHANGES, CHANGES_CARD, None, false);
    let r = ui.radio_value(&mut st.choice, Choice::SaveChanges, SAVE_CHANGES);
    card(&r, SAVE_CHANGES, SAVE_CHANGES_CARD, saving, false);
    let r = ui.radio_value(&mut st.choice, Choice::SaveCopy, SAVE_COPY);
    card(&r, SAVE_COPY, SAVE_COPY_CARD, saving, false);
    let copy = st.choice == Choice::SaveCopy;
    let reason = saving.or((!copy).then_some(COPY_NOT_PICKED));
    ui.horizontal(|ui| {
        ui.add_space(metrics::INDENT);
        ui.vertical(|ui| {
            ui.add_enabled_ui(copy, |ui| name_field(ui, t, st, label_w, reason));
        });
    });
    let r = ui.radio_value(&mut st.choice, Choice::DontSave, DONT_SAVE);
    card(&r, DONT_SAVE, DONT_SAVE_CARD, saving, false);
}

/// The note for a design that changed after Send: it goes without saving.
pub fn changed_note(ui: &mut Ui, t: &Tokens) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
        let r = hover_label(ui, RichText::new(CHANGED_HEADING).color(t.text).strong());
        card(
            &r,
            CHANGED_HEADING,
            &super::groups::by_sentence(CHANGED_TEXT),
            None,
            false,
        );
        let r = hover_label(ui, RichText::new(CHANGED_TEXT).color(t.text_dim));
        card(
            &r,
            CHANGED_HEADING,
            &super::groups::by_sentence(CHANGED_TEXT),
            None,
            false,
        );
    });
}

/// What the [`Saver`] runs.
#[derive(Debug, Clone, PartialEq)]
pub enum SaveWork {
    /// Saves the design of a job waiting at its first start check
    /// ([`flatcraft_engine::save_offer::save_for_job`]).
    ForJob { job: JobId, target: SaveTarget },
    /// Saves the design, then queues its send to a file machine
    /// ([`flatcraft_engine::unlocked::queue_window_send_saving`]).
    AndSend {
        doc_id: u64,
        plotter_id: String,
        machine_id: Option<String>,
        only: Option<BTreeSet<ObjectId>>,
        target: SaveTarget,
    },
}

/// What the window does once the save is written.
#[derive(Debug, Clone, PartialEq)]
pub enum After {
    /// Starts the job at this check.
    Start {
        job: JobId,
        /// [`flatcraft_engine::jobs::Check::number`].
        number: u64,
        step_index: usize,
        reason: CheckReason,
    },
    /// Follows the queued send of this document.
    Send {
        doc_id: u64,
        material: Option<String>,
    },
}

/// A finished save: the job it was for (or queued) and the file written.
pub type Saved = Result<(Option<JobId>, PathBuf), CommandError>;

/// What runs a [`SaveWork`]: [`run`], or a test's stand-in.
type Runner = Arc<dyn Fn(&SharedSession, SaveWork) -> Saved + Send + Sync>;

/// One save at a time on a thread of its own ("flatcraft-save"), never on
/// the UI thread.
#[derive(Default)]
pub struct Saver {
    running: Option<(After, Receiver<Saved>)>,
    runner: Option<Runner>,
}

impl std::fmt::Debug for Saver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Saver")
            .field("running", &self.running.as_ref().map(|(a, _)| a))
            .finish()
    }
}

/// Runs `work` as the person, off the UI thread.
fn run(session: &SharedSession, work: SaveWork) -> Saved {
    match work {
        SaveWork::ForJob { job, target } => {
            flatcraft_engine::save_offer::save_for_job(session, job, &target)
                .map(|path| (Some(job), path))
        }
        SaveWork::AndSend {
            doc_id,
            plotter_id,
            machine_id,
            only,
            target,
        } => flatcraft_engine::unlocked::queue_window_send_saving(
            session,
            doc_id,
            &plotter_id,
            machine_id.as_deref(),
            only,
            &target,
        )
        .map(|(id, path)| (Some(id), path)),
    }
}

impl Saver {
    /// Tests only: runs `f` in place of the engine's save.
    #[doc(hidden)]
    pub fn set_runner(
        &mut self,
        f: impl Fn(&SharedSession, SaveWork) -> Saved + Send + Sync + 'static,
    ) {
        self.runner = Some(Arc::new(f));
    }

    /// True while a save for the start of job `job` runs or its answer
    /// was not taken yet: from the press of Start, before the save thread
    /// reaches the engine.
    pub fn saving_for(&self, job: JobId) -> bool {
        matches!(&self.running, Some((After::Start { job: j, .. }, _)) if *j == job)
    }

    /// True while a save runs or its answer was not taken yet.
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Starts `work` and asks `ctx` for a frame when it is done. Refuses
    /// (false, nothing starts) while another save runs: the slot never
    /// loses an `After`.
    pub fn start(
        &mut self,
        ctx: &egui::Context,
        session: &SharedSession,
        work: SaveWork,
        after: After,
    ) -> bool {
        if self.running.is_some() {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        let here = tx.clone();
        let in_place = work.clone();
        let shared = session.clone();
        let repaint = ctx.clone();
        let runner: Runner = self
            .runner
            .clone()
            .unwrap_or_else(|| Arc::new(|s: &SharedSession, w: SaveWork| run(s, w)));
        let on_thread = Arc::clone(&runner);
        let spawned = std::thread::Builder::new()
            .name("flatcraft-save".into())
            .spawn(move || {
                let _ = tx.send(on_thread(&shared, work));
                repaint.request_repaint();
            });
        if spawned.is_err() {
            // No thread: save here rather than never, and take the answer
            // in the next frame.
            let _ = here.send(runner(session, in_place));
            ctx.request_repaint();
        }
        self.running = Some((after, rx));
        true
    }

    /// The finished save, if any. A thread that died answers with an
    /// internal error.
    pub fn poll(&mut self) -> Option<(After, Saved)> {
        let (_, rx) = self.running.as_ref()?;
        let saved = match rx.try_recv() {
            Ok(saved) => saved,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(CommandError::Failed(SAVE_LOST.into())),
        };
        let (after, _) = self.running.take()?;
        Some((after, saved))
    }
}
