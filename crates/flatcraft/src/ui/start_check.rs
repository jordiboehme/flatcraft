//! The start check: before a knife (or pen) moves on a machine, the
//! person checks that the machine is set up like the job needs: machine,
//! mat, material and blade (or pen), each with an optional tick box, the
//! mat drawn with the job's shapes where they will be cut, what the
//! person does by hand since the last job or step in one amber box (the
//! step's note first), and what FlatCraft changes on its own.
//!
//! A card in Jobs, under the step its job waits at, one card for every
//! job that waits at its check (`JobState::Waiting` for a start, the next
//! step, a resume or after a failure; never for a folder wait, which the
//! folder picker answers in [`super::sends`]). No card opens over
//! anything: the job waits until the person comes to Jobs. An agent's
//! knife job waits here too: the person's click on the start button lets
//! it go (`JobRunner::start_if` with `Origin::User`), or the agent's
//! `jobs.start` while the person turned on "Allow agents to start jobs".
//! "Not now" folds the card to its title with "Show the check"; the job
//! keeps waiting. Nothing in a session without a window. Enter and
//! Escape do nothing to a card; the start button takes a click (with
//! "Reach the start button with the keyboard", Tab reaches the picked
//! card's start button only, see [`super::dialog::start_button`]), and a
//! card ignores its buttons for its first [`QUIET`] in Jobs, also for a
//! press that began then and ends later. The Jobs bar's Start is the
//! picked card's start, with the same guard.
//!
//! The check of a job's first step (a start, or after a failure) also
//! offers to save the person's design first ([`super::save_offer`]): a
//! design without a file gets a tick box, a name and a folder, one with
//! unsaved changes gets three choices, and one that changed after Send a
//! note. The save runs on the [`super::save_offer::Saver`]; the card
//! stays meanwhile and the job starts once the file is written
//! ([`super::FlatCraftApp::pump_saves`]). "Not now" stays available, and
//! then nothing starts.
//!
//! A job run again waits here too when its machine changed since then
//! ([`Check::changed_since`]), on every kind of machine. Its card says
//! what changed and offers two ways: "Run it as then"
//! (`JobRunner::start_as_then`, with exactly the lines the card showed)
//! and "Use these settings instead" ([`super::jobs::again`]). The Jobs
//! bar starts no such job. Other lines are another check: a new card.
//!
//! When a step differs from the last good cut of its material on the
//! job's plotter, a card names what differs ([`super::recall`]); its "Use
//! those" puts the good values on the design and sends it again, and this
//! job is cancelled once the new one is queued.
//!
//! The runner is only called with the session lock released.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::Instant;

use egui::{RichText, Ui};
use flatcraft_device::TransportSpec;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::JobRunner;
use flatcraft_engine::jobs::check::in_colour;
use flatcraft_engine::jobs::runner::OTHER_CHECK;
use flatcraft_engine::jobs::state::{Change, Check, CheckReason, JobState, ToolLine};
use flatcraft_engine::machine_tools::BladeOfJob;
use flatcraft_engine::recall::{StepNow, StepRecall, blade_differs, use_params};
use flatcraft_engine::save_offer::{JobOffer, job_offer};
use flatcraft_engine::session::CommandError;
use flatcraft_engine::session::Origin;

use super::dialog::Held;
use super::files::FileRequest;
use super::groups::card;
use super::inspector::blocks::{HintButton, Tone, tone_card, tone_card_with};
use super::job_picture::{self, OnePicture, Picture, Shows, Source};
use super::jobs::tree::Swatch;
use super::jobs::{again, picture_size};
use super::metrics;
use super::save_offer::{
    After, OfferState, PICKER_TITLE, SAVE_BUSY, SAVING_WHY, SaveWork, Saved, WAY_OUT_FILE_CHANGES,
    WAY_OUT_FILE_NEW, WAY_OUT_KNIFE_CHANGES, WAY_OUT_KNIFE_NEW, Where, changed_note, save_failed,
    save_why, today,
};
use super::settings::set_name;
use super::theme::Tokens;
use super::toasts::Toast;

/// The lead of a first start and of a resume.
pub const LEAD: &str = "Check that the machine is set up like this before it starts.";
/// The heading over what FlatCraft changes on its own (force, speed,
/// passes, strategy).
pub const MACHINE_CHANGES_HEADING: &str = "FlatCraft changes on its own";
/// The heading over what the person does by hand before the step, in
/// order.
pub const DO_THIS_NOW: &str = "Do this now";
/// The hover card of [`DO_THIS_NOW`].
pub const DO_THIS_NOW_CARD: &str = "Do these at the machine before you start, top to bottom. The first one is the note the step was given, if it has one. Like a pit stop: everything done, then go.";
/// Under the Mat line when the step before keeps the mat loaded.
pub const MAT_STAYS: &str = "do not move the mat, or the steps will not line up";
/// Under the Blade line.
pub const BLADE_SUB: &str = "turn the blade cap before loading";
/// The Blade line of a material that names no blade setting.
pub const BLADE_ANY: &str = "No setting named for this material";
/// The Pen line.
pub const PEN_LINE: &str = "Put the pen in the holder";
/// The Blade line: the blade's name on a machine with a list of tools, and
/// the number to turn its cap to.
pub fn blade_line(name: Option<&str>, setting: Option<&str>) -> String {
    match (name, setting) {
        (Some(name), Some(n)) => format!("{name}, set to {n}"),
        (Some(name), None) => name.to_string(),
        (None, Some(n)) => format!("Set to {n}"),
        (None, None) => BLADE_ANY.to_string(),
    }
}
/// The Pen line of a named pen.
pub fn pen_line(name: &str) -> String {
    format!("Put {name} in the holder")
}
/// Under the lines.
pub const FOOTER: &str = "Ticking the boxes is optional; they are there to help.";
/// The button that keeps the job waiting.
pub const NOT_NOW: &str = "Not now";
/// The button that ends the job (between steps, at a resume, after a
/// failure).
pub const STOP_JOB: &str = "Stop the job";
/// The accessible name of the mat drawing.
pub const DRAWING_NAME: &str = "The mat with the job's shapes";
/// The button of a card folded with "Not now".
pub const OPEN_AGAIN: &str = "Show the check";
/// The hover card of [`OPEN_AGAIN`].
pub const OPEN_AGAIN_CARD: &str = "Opens this job's start check again: what to set up on the machine, and the button that starts it.";
/// The hover card of [`NOT_NOW`].
pub const NOT_NOW_HINT: &str = "Folds this check to its title and starts nothing. The job keeps waiting, and the jobs behind it on this machine wait too. Show the check opens it again.";
/// Why the start button of a Simulator job's card waits.
pub const SIM_HOLD: &str = "The simulation of the step before plays first.";
/// The hover card of [`STOP_JOB`].
pub const STOP_HINT: &str = "Ends the whole job here. The steps that did not run yet are dropped, and nothing more is sent for this job.";
/// The hover card of a tick box.
pub const TICK_HINT: &str = "Tick it once this is right on your machine. Ticking is optional: it only helps you keep track, and the start button works without it.";
/// The heading of what differs on the machine since the job that runs
/// again ran ([`Check::changed_since`]).
pub const CHANGED: &str = "Changed since then";
/// The hover card of [`CHANGED`].
pub const CHANGED_CARD: &str = "The settings of your plotter, its mat or its blades are not the way they were when this job ran. Run it as then keeps the old ones, which is fine if that is what you want. To have the job planned for the machine as it is now, press Use these settings instead. That works only while no part of the job has run.";
/// The start button of a job on a changed machine.
pub const AS_THEN: &str = "Run it as then";
/// The hover card of [`AS_THEN`].
pub const AS_THEN_CARD: &str = "Runs the job exactly as it was sent then, with the old settings of the plotter, its mat and its blades. On a plotter it moves right away.";
/// The other way for such a job.
pub const USE_INSTEAD: &str = "Use these settings instead";
/// The hover card of [`USE_INSTEAD`].
pub const USE_INSTEAD_CARD: &str = "Takes this job out of the line, opens its project file and puts the job's settings back on it. Then send it from Prepare, and FlatCraft plans it for the machine as it is now.";
/// Why [`USE_INSTEAD`] is dimmed once a part of the job ran.
pub const USE_LATE_WHY: &str =
    "A part of this job ran already. Run the rest as then, or stop the job.";
/// The line under the test machine's name: it moves nothing and is
/// always ready.
pub const TEST_MACHINE_LINE: &str = "Test machine, ready";

/// How long a card ignores its buttons after it first shows in Jobs: a
/// click or key meant for something else never answers it.
pub const QUIET: std::time::Duration = std::time::Duration::from_millis(500);
/// How soon the window asks again for the answer of a slow disk
/// ([`FolderLook`]).
const LOOK_AGAIN: std::time::Duration = std::time::Duration::from_millis(100);
/// The largest side of the mat drawing, in points.
pub const DRAWING: f32 = 160.0;
/// The largest side of its texture: sharp on a Retina screen.
const DRAWING_PX: u32 = 2 * DRAWING as u32;

/// Under the dimmed start button while the design waits for a folder.
pub const NO_FOLDER_LINE: &str = "Pick a folder above to start.";

/// The title of `c`.
pub fn title(c: &Check) -> String {
    title_as(c, &c.job)
}

/// The title of `c` for the job named `job` (the tab's name of a design
/// without a file, see [`StartCheck::name`]).
pub fn title_as(c: &Check, job: &str) -> String {
    match &c.reason {
        CheckReason::NextStep => format!(
            "Step {} of {} - {}",
            c.step_index + 1,
            c.step_count,
            c.step_name
        ),
        CheckReason::Resume => format!("Resume \"{job}\" on {}?", c.machine),
        _ => format!("Start \"{job}\" on {}?", c.machine),
    }
}

/// The line under the machine's name: the model, whether it is
/// connected, and what stands in the way of a start.
pub fn plug_line(c: &Check) -> String {
    if c.test_machine {
        return TEST_MACHINE_LINE.to_string();
    }
    let plug = if c.connected {
        "connected"
    } else {
        "not connected"
    };
    match c.blocked.as_deref() {
        None => format!("{}, {plug}", c.model),
        Some(flatcraft_engine::jobs::usb::SENDING_ELSEWHERE) => {
            format!("{}, {plug}, {SENDING_ELSEWHERE_WORDS}", c.model)
        }
        Some(_) => format!("{}, {plug}, {NEEDS_RESET_WORDS}", c.model),
    }
}

/// The end of [`plug_line`] for a plotter that needs a reset.
pub const NEEDS_RESET_WORDS: &str = "needs a reset";

/// The end of [`plug_line`] while another FlatCraft sends to the plotter.
pub const SENDING_ELSEWHERE_WORDS: &str = "another FlatCraft window is sending to it";

/// The lead of `c`.
pub fn lead(c: &Check) -> String {
    match &c.reason {
        CheckReason::NextStep => format!(
            "Step {} is done. Change these before the next step starts.",
            c.step_index
        ),
        _ => LEAD.to_string(),
    }
}

/// The line about the failure before the job, for a check after one.
pub fn failure_line(c: &Check) -> Option<String> {
    match &c.reason {
        CheckReason::AfterFailure(why) => Some(format!(
            "The job before this one on {} did not finish: {why}",
            c.machine
        )),
        _ => None,
    }
}

/// The filled button of `c`.
pub fn start_label(c: &Check) -> String {
    if !c.changed_since.is_empty() {
        return AS_THEN.into();
    }
    match (&c.reason, &c.tool) {
        (_, ToolLine::Pen { .. }) => "Start drawing".into(),
        (CheckReason::NextStep, _) => format!("Start step {}", c.step_index + 1),
        _ => "Start cutting".into(),
    }
}

/// The hover card of the filled button of `c`.
pub fn start_hint(c: &Check) -> &'static str {
    if !c.changed_since.is_empty() {
        return AS_THEN_CARD;
    }
    match c.tool {
        ToolLine::Pen { .. } => {
            "Sends this to the machine: the pen starts drawing now. Check the lines above first."
        }
        ToolLine::Blade { .. } => {
            "Sends this to the machine: the knife starts moving now. Check the lines above first."
        }
    }
}

/// True when the check offers "Stop the job": the job ran before (a next
/// step, a resume) or the job before it failed.
pub fn stops(c: &Check) -> bool {
    matches!(
        c.reason,
        CheckReason::NextStep | CheckReason::Resume | CheckReason::AfterFailure(_)
    )
}

/// True for a check the start check answers (not a folder wait).
pub fn is_start_check(c: &Check) -> bool {
    c.reason != CheckReason::Folder
}

/// Which check of a job: the same job waits again at a later step or a
/// resume, and that check shows again. A job that asks again at the same
/// step has the same key but another [`Check::number`], and gets a new card.
pub type Key = (JobId, usize, &'static str);

pub(crate) fn key(id: JobId, c: &Check) -> Key {
    let kind = match c.reason {
        CheckReason::Start => "start",
        CheckReason::NextStep => "next",
        CheckReason::Resume => "resume",
        CheckReason::AfterFailure(_) => "failure",
        CheckReason::Folder => "folder",
    };
    (id, c.step_index, kind)
}

/// The numbered lines of `actions`: "1. ...", one per line.
pub fn numbered(actions: &[String]) -> String {
    actions
        .iter()
        .enumerate()
        .map(|(i, a)| format!("{}. {a}", i + 1))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The start check of one waiting job: a card in Jobs.
pub struct StartCheck {
    pub job: JobId,
    pub check: Check,
    /// The name the title gives the job: the tab's name of the design
    /// when the job has no file name of its own (the save area under the
    /// title names it the same way); `None` keeps the job's own name.
    pub name: Option<String>,
    /// The colour of the step it is about (`Tokens::step_colours`), a dot
    /// before the head of the card between steps (a step with a material
    /// colour shows its square there); `None` shows no mark.
    pub colour: Option<u8>,
    /// The tick boxes: machine, mat, material, blade or pen.
    pub ticked: [bool; 4],
    /// Why its start button waits for something else than the machine or
    /// a save, set every frame: a Simulator job's step before still plays
    /// ([`SIM_HOLD`]).
    pub hold: Option<&'static str>,
    /// The mark of the job's machine (Eject, an end not seen, a reset),
    /// with its line and button on the card; set every frame.
    pub(crate) mark: Option<super::machines_panel::Marked>,
    /// What to say about the blade: nobody told FlatCraft which one it is,
    /// or it was told after the job was made; set every frame in Jobs, only to
    /// show it.
    pub(crate) blade: Option<BladeOfJob>,
    /// The save area: the person's design has no file or unsaved changes
    /// (only at the check of the first step, with "Offer to save" on).
    pub offer: Option<OfferState>,
    /// Whether the last save folder is there, while the disk did not
    /// answer yet: the area shows no folder until then.
    look: Option<FolderLook>,
    /// The design changed after Send: a note says it goes without saving.
    pub changed: bool,
    /// The design was saved meanwhile exactly as clicked: Start notes
    /// this file on the job (with "Offer to save" on or off).
    pub adopt: Option<PathBuf>,
    /// A save of this job runs ([`JobRunner::is_saving`], or the window's
    /// saver works for it), from a check the person closed with "Not now":
    /// Start waits for it.
    pub job_saving: bool,
    /// The window's one [`super::save_offer::Saver`] is busy with a save
    /// that is not this check's: Start waits when it would save too.
    pub saver_busy: bool,
    /// What differs from the last good cut, step by step
    /// ([`super::FlatCraftApp::with_recall`]); empty shows no card.
    pub recall: Vec<StepRecall>,
    /// Why "Use those" is dimmed now, set every frame
    /// ([`super::FlatCraftApp::use_why`]).
    pub use_why: Option<&'static str>,
    /// "Use those" was clicked in this frame.
    use_clicked: bool,
    /// The job writes a file: nothing on the card is about a mat.
    writes_file: bool,
    /// Where "Use these settings instead" goes; `None` for a job that
    /// repeats none.
    pub(crate) instead: Option<again::Instead>,
    /// The job's thumbnail (PNG): the mat with the sheet and the shapes.
    drawing: Option<Arc<Vec<u8>>>,
    picture: OnePicture,
}

/// What the save area of a start check is about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum OfferFor {
    /// A design without a file.
    New,
    /// This file, which has unsaved changes.
    Changes(PathBuf),
}

/// What the start check of a job offers about saving its design, read
/// from the session alone (see [`super::FlatCraftApp::job_offer`]): cheap
/// enough for every frame. [`super::FlatCraftApp::take_offer`] puts it on
/// a card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OfferNow {
    /// The save area.
    area: Option<OfferFor>,
    /// The "changed after Send" note.
    changed: bool,
    /// A file the design was saved to meanwhile.
    adopt: Option<PathBuf>,
}

/// A look whether the last save folder is still there, on a thread of
/// its own: a disk that hangs never holds the window.
struct FolderLook(Receiver<Option<PathBuf>>);

impl FolderLook {
    /// Looks for `folder` with `check`. Without a thread there is no
    /// answer, and the person picks the folder.
    fn start(check: &FolderCheck, folder: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let check = check.clone();
        let _ = std::thread::Builder::new()
            .name("flatcraft-folder".into())
            .spawn(move || {
                let there = (check.0)(&folder);
                let _ = tx.send(there.then_some(folder));
            });
        Self(rx)
    }

    /// The answer, waiting for it until `deadline` at most; `None` while
    /// there is none. `Some(None)`: no such folder.
    fn answer(&self, deadline: Instant) -> Option<Option<PathBuf>> {
        let left = deadline.saturating_duration_since(Instant::now());
        match self.0.recv_timeout(left) {
            Ok(folder) => Some(folder),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => Some(None),
        }
    }
}

impl std::fmt::Debug for StartCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartCheck")
            .field("job", &self.job)
            .field("check", &self.check)
            .field("ticked", &self.ticked)
            .finish_non_exhaustive()
    }
}

impl StartCheck {
    pub fn new(job: JobId, check: Check, drawing: Option<Arc<Vec<u8>>>) -> Self {
        Self {
            job,
            check,
            name: None,
            colour: None,
            ticked: [false; 4],
            hold: None,
            mark: None,
            blade: None,
            offer: None,
            look: None,
            changed: false,
            adopt: None,
            job_saving: false,
            saver_busy: false,
            recall: Vec::new(),
            use_why: None,
            use_clicked: false,
            writes_file: false,
            instead: None,
            drawing: drawing.filter(|d| !d.is_empty()),
            picture: OnePicture::new(Shows::Whole, DRAWING_PX),
        }
    }

    /// The title of this check (see [`StartCheck::name`]).
    pub fn title(&self) -> String {
        title_as(&self.check, self.name.as_deref().unwrap_or(&self.check.job))
    }

    /// What the start button starts, with its machine: the title, which
    /// names no machine between steps.
    pub fn starts(&self) -> String {
        match self.check.reason {
            CheckReason::NextStep => format!("{} on {}", self.title(), self.check.machine),
            _ => self.title(),
        }
    }

    /// Names the job `name` in the title (see [`StartCheck::name`]).
    pub fn with_name(mut self, name: Option<String>) -> Self {
        self.name = name;
        self
    }

    /// True while the card already offers `now`: it stays as it is, with
    /// what the person typed.
    fn offers(&self, now: &OfferNow) -> bool {
        let area = self.offer.as_ref().map(|o| match &o.file {
            None => OfferFor::New,
            Some(file) => OfferFor::Changes(file.clone()),
        });
        area == now.area && self.changed == now.changed && self.adopt == now.adopt
    }

    /// Takes the answer about the last save folder, waiting for it until
    /// `deadline` at most: it goes into the area unless the person picked
    /// a folder meanwhile. True while there is no answer yet.
    fn take_folder(&mut self, deadline: Instant) -> bool {
        let Some(look) = &self.look else {
            return false;
        };
        let Some(folder) = look.answer(deadline) else {
            return true;
        };
        self.look = None;
        if let Some(offer) = &mut self.offer
            && offer.folder.is_none()
        {
            offer.folder = folder;
        }
        false
    }

    /// True while this check's own save runs.
    pub fn saving(&self) -> bool {
        self.offer.as_ref().is_some_and(|o| o.saving)
    }

    /// Why the start button waits for a save (a save of this job, the
    /// area's own reason, then a save of another design), read after the
    /// area drew in this frame.
    pub fn save_hold(&self) -> Option<&'static str> {
        save_hold(self.offer.as_ref(), self.job_saving, self.saver_busy)
    }
    /// A dot of the step colour `colour` before the head (see
    /// [`StartCheck::colour`]).
    pub fn with_colour(mut self, colour: Option<u8>) -> Self {
        self.colour = colour;
        self
    }

    /// Which check this is (see [`key`]).
    pub fn key(&self) -> Key {
        key(self.job, &self.check)
    }

    /// The mat drawing and its size on the card, which it has from the
    /// start; the picture comes once it is decoded. Of a job run again it
    /// comes from a file anybody can edit.
    fn drawing(&mut self, ctx: &egui::Context) -> Option<(egui::Vec2, Option<Picture>)> {
        let png = self.drawing.as_ref()?;
        let (w, h) = picture_size(png)?;
        let key = format!("start-check-{}", self.job.0);
        let picture = self.picture.get(ctx, &key, || Source::Png(Arc::clone(png)));
        if picture.is_none() && !self.picture.waits_for(&key) {
            return None;
        }
        let size = job_picture::fitted(egui::vec2(w as f32, h as f32), egui::Vec2::splat(DRAWING));
        Some((size, picture))
    }
}

/// See [`StartCheck::save_hold`]. Another design's save holds Start back
/// only when this check would save too: without a save, Start works.
fn save_hold(
    offer: Option<&OfferState>,
    job_saving: bool,
    saver_busy: bool,
) -> Option<&'static str> {
    // This job's save first: whatever the area says, it waits for that.
    job_saving
        .then_some(SAVING_WHY)
        .or_else(|| offer.and_then(|o| o.blocked(Where::Knife)))
        .or_else(|| {
            let saves = offer.is_some_and(|o| !o.saving && o.target().is_some());
            (saver_busy && saves).then_some(SAVE_BUSY)
        })
}

/// What the person did on a card in a frame: done after the frame drew
/// ([`super::FlatCraftApp::start_check_cards`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardAnswer {
    /// The start button (or the Jobs bar's Start for the picked card).
    Start,
    /// "Stop the job".
    Stop,
    /// "Not now": the card folds to its title.
    NotNow,
    /// "Show the check": a folded card opens again.
    Show,
    /// "Use these settings instead" of a job on a changed machine.
    UseSettings,
}

/// Looks whether a folder is there; tests replace it.
#[derive(Clone)]
pub struct FolderCheck(pub Arc<dyn Fn(&Path) -> bool + Send + Sync>);

impl Default for FolderCheck {
    fn default() -> Self {
        Self(Arc::new(Path::is_dir))
    }
}

impl std::fmt::Debug for FolderCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FolderCheck")
    }
}

/// When a card showed.
#[derive(Debug, Clone)]
struct Seen {
    at: Instant,
    /// What went down in its quiet moment and is not up again.
    held: Held,
    /// Part of the ids on the card: a press that began on the card
    /// before never ends as a click on this one.
    turn: u64,
    /// The buttons stand at the foot of the panel ([`foot_ui`]).
    at_foot: bool,
    /// Part of the ids of its buttons, new whenever they move between the
    /// card and the foot.
    buttons: u64,
}

/// The buttons of a card that stand at the foot of the Jobs panel, with
/// what the card worked out for them in this frame ([`card_in`]).
pub(crate) struct Foot {
    key: Key,
    /// [`Seen::buttons`].
    buttons: u64,
    blocked: Option<String>,
    guard: super::dialog::StartGuard,
    too_soon: bool,
}

/// The start checks of the window: one card per job that waits at its
/// check, in the runner's order, and what each card went through.
#[derive(Debug, Default)]
pub struct StartChecks {
    /// One per job waiting at a start check, in the runner's order.
    pub cards: Vec<StartCheck>,
    /// Folded with "Not now" (D9). A later check of the same job is
    /// another key and opens unfolded.
    folded: HashSet<Key>,
    /// When each card showed in Jobs, by the window's clock: it ignores
    /// its buttons for [`QUIET`] from then (D11). A card drawn again after
    /// a frame without it (back in Jobs, unfolded) starts again.
    first_seen: HashMap<Key, Seen>,
    /// How often a card showed ([`Seen::turn`]).
    turns: u64,
    /// The pass each card was last drawn in.
    drawn: HashMap<Key, u64>,
    /// Every key that was down when the card showed is up again: a key
    /// press may count on its start button.
    armed: HashSet<Key>,
    /// A job waits for a folder to save into: it has no card, but its
    /// button stands under its step.
    folder_waits: bool,
    /// The runner's revision at the last look.
    scanned: Option<u64>,
    /// What the person did on the cards and the Jobs bar in this frame.
    answers: Vec<(Key, CardAnswer)>,
    /// The mark buttons pressed on the cards in this frame.
    pub(crate) marks: Vec<super::machines_panel::MarkAsk>,
    /// Looks whether the last save folder is there, on a thread of its
    /// own and only for a new offer ([`FolderLook`]).
    pub folder_check: FolderCheck,
}

impl StartChecks {
    /// The card of job `job`, if it waits at its start check.
    pub fn card(&self, job: JobId) -> Option<&StartCheck> {
        self.cards.iter().find(|c| c.job == job)
    }

    pub(crate) fn card_mut(&mut self, job: JobId) -> Option<&mut StartCheck> {
        self.cards.iter_mut().find(|c| c.job == job)
    }

    /// How many jobs wait at a start check, folded cards too.
    pub fn waiting(&self) -> usize {
        self.cards.len()
    }

    /// True while a card waits for the disk to say whether the last save
    /// folder is there.
    pub fn looking(&self) -> bool {
        self.cards.iter().any(|c| c.look.is_some())
    }

    /// Takes the mat drawings that came in.
    pub(crate) fn take_drawings(&mut self, ctx: &egui::Context) {
        for card in &mut self.cards {
            card.picture.take(ctx);
        }
    }

    /// The mat drawing of a card is being decoded.
    pub fn draws(&self) -> bool {
        self.cards.iter().any(|c| c.picture.busy())
    }

    /// Opens the folded card of job `job` again.
    pub fn show(&mut self, job: JobId) {
        self.folded.retain(|k| k.0 != job);
    }

    /// True while the card of job `job` is folded with "Not now".
    pub fn folded(&self, job: JobId) -> bool {
        self.card(job)
            .is_some_and(|c| self.folded.contains(&c.key()))
    }

    /// True while the card of job `job` ignores its buttons at `now`: it
    /// did not show in Jobs yet, or less than [`QUIET`] ago.
    pub fn quiet(&self, job: JobId, now: Instant) -> bool {
        self.quiet_left(job, now).is_some()
    }

    /// True when a click of this frame does not count for the card of job
    /// `job`: the card is quiet, or the press began while it was. (A key
    /// held since then never gets to a button, see [`Held::follow`].)
    pub(crate) fn too_soon(&self, job: JobId, now: Instant, ctx: &egui::Context) -> bool {
        let seen = self.card(job).and_then(|c| self.first_seen.get(&c.key()));
        self.quiet(job, now) || seen.is_some_and(|s| s.held.ends(ctx))
    }

    fn quiet_left(&self, job: JobId, now: Instant) -> Option<std::time::Duration> {
        let Some(c) = self.card(job) else {
            return Some(QUIET);
        };
        let Some(seen) = self.first_seen.get(&c.key()) else {
            return Some(QUIET);
        };
        QUIET
            .checked_sub(now.saturating_duration_since(seen.at))
            .filter(|d| !d.is_zero())
    }

    /// The answers of this frame, by job (for a window of its own in the
    /// tests; the app takes them itself).
    pub fn take_answers(&mut self) -> Vec<(JobId, CardAnswer)> {
        std::mem::take(&mut self.answers)
            .into_iter()
            .map(|(k, a)| (k.0, a))
            .collect()
    }

    /// True when the card of job `job` was drawn whole in the pass before
    /// `pass`: the Jobs bar, drawn before the cards, may start it.
    pub(crate) fn on_screen(&self, job: JobId, pass: u64) -> bool {
        self.card(job)
            .and_then(|c| self.drawn.get(&c.key()))
            .is_some_and(|p| p + 1 >= pass)
    }

    /// The Jobs bar's Start for the card `key`, done after the frame. Never
    /// for a job on a changed machine, which only its card starts.
    pub fn start_from_bar(&mut self, key: Key) {
        let changed = self
            .card(key.0)
            .is_some_and(|c| !c.check.changed_since.is_empty());
        if !changed {
            self.answers.push((key, CardAnswer::Start));
        }
    }

    /// Forgets the card of `key` was ever shown: drawn next, it is quiet
    /// again and arms again.
    fn unseen(&mut self, key: &Key) {
        self.first_seen.remove(key);
        self.drawn.remove(key);
        self.armed.remove(key);
    }

    /// Keeps only what belongs to the cards there are.
    fn prune(&mut self) {
        let keys: HashSet<Key> = self.cards.iter().map(StartCheck::key).collect();
        self.folded.retain(|k| keys.contains(k));
        self.first_seen.retain(|k, _| keys.contains(k));
        self.drawn.retain(|k, _| keys.contains(k));
        self.armed.retain(|k| keys.contains(k));
    }
}

/// `words` with the square of `swatch` right after the last one, also when
/// they wrap: they leave its room free on every line.
fn words(ui: &mut Ui, t: &Tokens, words: RichText, swatch: Option<&Swatch>) {
    let Some(swatch) = swatch else {
        ui.add(egui::Label::new(words).wrap());
        return;
    };
    let side = metrics::MARKER_W;
    let room = ui.available_width() - metrics::SPACE_4 - side;
    let galley = egui::WidgetText::from(words).into_galley(
        ui,
        Some(egui::TextWrapMode::Wrap),
        room,
        egui::TextStyle::Body,
    );
    let last = galley.rows.last().map(|row| row.rect());
    let r = ui.add(egui::Label::new(galley));
    let last = last
        .unwrap_or(egui::Rect::ZERO)
        .translate(r.rect.min.to_vec2());
    let at = egui::Rect::from_center_size(
        last.right_center() + egui::vec2(metrics::SPACE_4 + side / 2.0, 0.0),
        egui::Vec2::splat(side),
    );
    let square = ui.interact(at, r.id.with("swatch"), egui::Sense::hover());
    super::jobs::panel::paint_swatch(ui, t, swatch, at, &square);
}

/// One line: a tick box with the line's name (without `ticked` only the
/// name), then its value and a dimmed line under it.
fn line(
    ui: &mut Ui,
    t: &Tokens,
    ticked: Option<&mut bool>,
    name: &str,
    value: &str,
    sub: Option<&str>,
    extra: impl FnOnce(&mut Ui),
) {
    line_with(ui, t, ticked, name, (value, None), (sub, None), extra);
}

/// [`line`], the value and the line under it each with the colour square it
/// is about.
fn line_with(
    ui: &mut Ui,
    t: &Tokens,
    ticked: Option<&mut bool>,
    name: &str,
    (value, value_square): (&str, Option<&Swatch>),
    (sub, sub_square): (Option<&str>, Option<&Swatch>),
    extra: impl FnOnce(&mut Ui),
) {
    ui.horizontal_top(|ui| {
        // The tick boxes in one column, at the top of their line.
        ui.allocate_ui_with_layout(
            egui::vec2(metrics::LABEL_MAX, metrics::CONTROL),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.set_min_width(metrics::LABEL_MAX);
                let Some(ticked) = ticked else {
                    ui.label(RichText::new(name).color(t.text));
                    return;
                };
                let r = ui.checkbox(ticked, name);
                set_name(ui, &r, name);
                card(&r, name, TICK_HINT, None, false);
            },
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            let value = RichText::new(value).color(t.text).strong();
            words(ui, t, value, value_square);
            if let Some(sub) = sub {
                words(ui, t, RichText::new(sub).color(t.text_dim), sub_square);
            }
            extra(ui);
        });
    });
}

/// Draws the card of job `job` (nothing when it has none): a frame with
/// the title, then folded only "Show the check", else the check
/// ([`body`]), the mark of its machine with its button, and the footer:
/// "Not now", "Stop the job" (when [`stops`]) and the start button
/// ([`super::dialog::start_button`]). `keyboard`: the person's "Reach the
/// start button with the keyboard" and this card is the picked one. For
/// its first [`QUIET`] in Jobs the card's buttons do nothing. What the
/// person did is done after the frame ([`StartChecks::take_answers`]).
pub fn card_ui(
    ui: &mut Ui,
    sc: &mut StartChecks,
    job: JobId,
    t: &Tokens,
    keyboard: bool,
    now: Instant,
) {
    card_in(ui, sc, job, t, keyboard, now, false);
}

/// [`card_ui`]. With `at_foot` its buttons are left out and returned, for
/// the foot of the panel ([`foot_ui`]). When they change their place, the
/// card is quiet again: they may stand where another card's just stood.
pub(crate) fn card_in(
    ui: &mut Ui,
    sc: &mut StartChecks,
    job: JobId,
    t: &Tokens,
    keyboard: bool,
    now: Instant,
    at_foot: bool,
) -> Option<Foot> {
    let i = sc.cards.iter().position(|c| c.job == job)?;
    let k = sc.cards[i].key();
    let ctx = ui.ctx().clone();
    let folded = sc.folded.contains(&k);
    // Drawn whole for the first time, or again after a frame without it:
    // quiet from now, armed again once every key is up, and a focus the
    // start button had belongs to the card it was.
    let mut reappears = false;
    let mut armed = false;
    if !folded {
        let pass = ctx.cumulative_pass_nr();
        let again = sc.drawn.get(&k).is_none_or(|p| p + 1 < pass);
        let before = sc.first_seen.get(&k).filter(|_| !again);
        reappears = before.is_none_or(|s| s.at_foot != at_foot);
        // What the person types on stays the same card.
        let turn = before.map(|s| s.turn);
        sc.drawn.insert(k, pass);
        if reappears {
            sc.turns += 1;
            let buttons = sc.turns;
            sc.first_seen.insert(
                k,
                Seen {
                    at: now,
                    held: Held::default(),
                    turn: turn.unwrap_or(buttons),
                    at_foot,
                    buttons,
                },
            );
            sc.armed.remove(&k);
        }
        armed = sc.armed.contains(&k);
        if !armed && ctx.input(|inp| inp.keys_down.is_empty()) {
            sc.armed.insert(k);
        }
    }
    let turn = sc.first_seen.get(&k).map(|s| s.turn);
    let buttons = sc.first_seen.get(&k).map_or(0, |s| s.buttons);
    let quiet = sc.quiet_left(job, now);
    if let Some(left) = quiet.filter(|_| !folded) {
        ctx.request_repaint_after(left);
    }
    // Too soon after the card showed: what comes in was meant for
    // something else.
    let too_soon = sc.too_soon(job, now, &ctx);
    if let Some(seen) = sc.first_seen.get_mut(&k) {
        seen.held.follow(&ctx, quiet.is_some());
    }
    let card = &mut sc.cards[i];
    let drawing = (!folded).then(|| card.drawing(&ctx)).flatten();
    let mut answer = None;
    let mut mark_ask = None;
    let mut foot = None;
    ui.push_id(("flatcraft-start-card", k, turn), |ui| {
        egui::Frame::new()
            .fill(t.surface)
            .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
            .corner_radius(t.radius)
            .inner_margin(metrics::CARD_PAD)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
                card_title(ui, card, t);
                if folded {
                    let r = ui.button(OPEN_AGAIN);
                    super::groups::card(&r, OPEN_AGAIN, OPEN_AGAIN_CARD, None, false);
                    if r.clicked() {
                        answer = Some(CardAnswer::Show);
                    }
                    return;
                }
                let (blocked, other_way) = body(ui, card, t, drawing, too_soon);
                if other_way {
                    answer = Some(CardAnswer::UseSettings);
                }
                // The step before plays in the Simulator first.
                let blocked = blocked.or(card.hold.map(str::to_string));
                if let Some(m) = &card.mark {
                    ui.add_space(metrics::SPACE_8);
                    mark_ask =
                        super::machines_panel::mark_lines(ui, t, &m.id, Some(m.mark), m.back_again);
                }
                let guard = super::dialog::StartGuard {
                    keyboard,
                    armed,
                    quiet: quiet.is_some(),
                    new_question: reappears,
                };
                let f = Foot {
                    key: k,
                    buttons,
                    blocked,
                    guard,
                    too_soon,
                };
                if at_foot {
                    foot = Some(f);
                    return;
                }
                ui.add_space(metrics::SPACE_8);
                answer = answer.or(card_buttons(ui, card, f, t));
            });
    });
    // "Show the check" always counts.
    if !too_soon {
        sc.marks.extend(mark_ask);
    }
    if let Some(a) = answer
        && (a == CardAnswer::Show || !too_soon)
    {
        sc.answers.push((k, a));
    }
    foot
}

/// Draws the buttons `foot` of a card at the foot of the Jobs panel, with
/// the card's own rules: the same guard, and nothing in its quiet moment.
/// What they start stands over them, always: another row may be picked, and
/// the card may be scrolled away.
pub(crate) fn foot_ui(ui: &mut Ui, sc: &mut StartChecks, foot: Foot, t: &Tokens) {
    let (k, too_soon) = (foot.key, foot.too_soon);
    let Some(card) = sc.cards.iter().find(|c| c.key() == k) else {
        return;
    };
    ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
    foot_title(ui, card, t);
    if let Some(a) = card_buttons(ui, card, foot, t).filter(|_| !too_soon) {
        sc.answers.push((k, a));
    }
}

/// The footer of `card`: "Not now", "Stop the job" (when [`stops`]), the
/// start button and why that one waits for a folder. Returns what was
/// pressed.
fn card_buttons(ui: &mut Ui, card: &StartCheck, f: Foot, t: &Tokens) -> Option<CardAnswer> {
    let c = &card.check;
    let blocked = f.blocked.as_deref();
    let mut answer = None;
    ui.push_id(("flatcraft-start-buttons", f.key, f.buttons), |ui| {
        ui.horizontal_wrapped(|ui| {
            let r = ui.button(NOT_NOW);
            super::groups::card(&r, NOT_NOW, NOT_NOW_HINT, None, false);
            if r.clicked() {
                answer = Some(CardAnswer::NotNow);
            }
            if stops(c) {
                let r = ui.button(RichText::new(STOP_JOB).color(t.danger));
                super::groups::card(&r, STOP_JOB, STOP_HINT, None, false);
                if r.clicked() {
                    answer = Some(CardAnswer::Stop);
                }
            }
            let label = start_label(c);
            let starts = card.starts();
            let start = super::dialog::start_button;
            if start(
                ui,
                &label,
                Some(&starts),
                start_hint(c),
                blocked,
                f.guard,
                t,
            ) {
                answer = Some(CardAnswer::Start);
            }
        });
        // Why the start button waits for a folder, under it.
        if blocked == Some(super::save_offer::NO_FOLDER_KNIFE) {
            let r = ui.add(
                egui::Label::new(
                    RichText::new(NO_FOLDER_LINE)
                        .font(metrics::secondary())
                        .color(t.text_dim),
                )
                .wrap()
                .sense(egui::Sense::hover()),
            );
            let why = super::save_offer::NO_FOLDER_KNIFE;
            super::groups::card(&r, &start_label(c), why, None, false);
        }
    });
    answer
}

/// The title line of a card: between steps the square of the step's
/// material colour, or the dot of its step colour when it has none, then
/// the title.
fn card_title(ui: &mut Ui, card: &StartCheck, t: &Tokens) {
    ui.horizontal_top(|ui| {
        step_mark(ui, card, t);
        ui.add(egui::Label::new(RichText::new(card.title()).color(t.text).strong()).wrap());
    });
}

/// [`StartCheck::starts`] over the buttons at the foot of the panel. Only
/// painted: a screen reader hears it with the start button.
fn foot_title(ui: &mut Ui, card: &StartCheck, t: &Tokens) {
    ui.horizontal_top(|ui| {
        step_mark(ui, card, t);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let width = ui.available_width();
        let text = ui.painter().layout(card.starts(), font, t.text, width);
        let (rect, _) = ui.allocate_exact_size(text.size(), egui::Sense::hover());
        ui.painter().galley(rect.min, text, t.text);
    });
}

/// The mark before a title between steps.
fn step_mark(ui: &mut Ui, card: &StartCheck, t: &Tokens) {
    let sheet = card.colour.and(card.check.material_colour);
    let head = card
        .colour
        .and_then(|i| t.step_colours.get(usize::from(i)).copied());
    if let Some(colour) = head {
        // The square itself has its name at the material's words.
        let h = metrics::line_height(ui, &egui::TextStyle::Body.resolve(ui.style()));
        let (slot, _) =
            ui.allocate_exact_size(egui::vec2(metrics::MARKER_W, h), egui::Sense::hover());
        if let Some(sheet) = sheet {
            let at =
                egui::Rect::from_center_size(slot.center(), egui::Vec2::splat(metrics::MARKER_W));
            super::jobs::panel::paint_square(ui, t, sheet, at);
        } else {
            ui.painter()
                .circle_filled(slot.center(), metrics::MARKER_W / 2.0, colour);
        }
    }
}

/// What changed on the machine since the job of `open` ran, and "Use these
/// settings instead". True when it was pressed.
fn changed_block(ui: &mut Ui, open: &StartCheck, t: &Tokens) -> bool {
    let other = HintButton {
        label: USE_INSTEAD,
        card: USE_INSTEAD_CARD,
        why: open.instead.as_ref().and_then(|i| i.why),
    };
    let title = Some((CHANGED, CHANGED_CARD));
    tone_card_with(ui, t, None, title, Tone::Warn, &[other], |ui| {
        // Each change stands alone, also where a line wraps.
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_8;
            for line in &open.check.changed_since {
                ui.add(egui::Label::new(RichText::new(line).color(t.text)).wrap());
            }
        });
    })
    .is_some()
}

/// Everything between the title and the footer of a job that writes a file:
/// what changed, and the machine. Nobody loads a mat for it. True when "Use
/// these settings instead" was pressed.
fn file_body(ui: &mut Ui, open: &StartCheck, t: &Tokens) -> bool {
    let c = &open.check;
    if let Some(text) = failure_line(c) {
        ui.add(egui::Label::new(RichText::new(text).color(t.text_dim)).wrap());
    }
    ui.add_space(metrics::SPACE_8);
    let other_way = !c.changed_since.is_empty() && changed_block(ui, open, t);
    ui.add_space(metrics::SPACE_8);
    line(ui, t, None, "Machine", &c.machine, Some(&c.model), |_| {});
    other_way
}

/// Everything between the title and the footer; returns the reason Start
/// waits, if any, and whether "Use these settings instead" was pressed.
pub(crate) fn body(
    ui: &mut Ui,
    open: &mut StartCheck,
    t: &Tokens,
    drawing: Option<(egui::Vec2, Option<Picture>)>,
    too_soon: bool,
) -> (Option<String>, bool) {
    if open.writes_file {
        return (open.check.blocked.clone(), file_body(ui, open, t));
    }
    let c = open.check.clone();
    // The lines under the title, dimmed: what failed, then what to check.
    for text in failure_line(&c).into_iter().chain([lead(&c)]) {
        ui.add(egui::Label::new(RichText::new(text).color(t.text_dim)).wrap());
    }
    let changed = open.changed;
    let (job_saving, saver_busy) = (open.job_saving, open.saver_busy);
    let use_why = open.use_why;
    let mut use_clicked = false;
    let mut other_way = false;
    if !c.changed_since.is_empty() {
        ui.add_space(metrics::SPACE_8);
        other_way = changed_block(ui, open, t);
    }
    // Before the save area, which is tall: in a low window it would push
    // what the person has to do below the edge.
    if !c.hand_actions.is_empty() {
        ui.add_space(metrics::SPACE_8);
        tone_card(
            ui,
            t,
            None,
            Some((DO_THIS_NOW, DO_THIS_NOW_CARD)),
            &numbered(&c.hand_actions),
            &[],
            None,
            Tone::Warn,
            &[],
        );
    }
    // The room before the next block: SPACE_8, SPACE_12 after the line.
    let mut gap = metrics::SPACE_8;
    // What happens to the design, apart from the check below by a hairline.
    let parted = if let Some(offer) = open.offer.as_mut() {
        ui.add_space(metrics::SPACE_8);
        super::save_offer::area(ui, t, offer, Where::Knife);
        true
    } else if changed {
        ui.add_space(metrics::SPACE_8);
        changed_note(ui, t);
        true
    } else {
        false
    };
    if parted {
        ui.add_space(metrics::SPACE_12);
        let y = ui.cursor().top();
        ui.painter().hline(
            ui.max_rect().x_range(),
            y,
            egui::Stroke::new(metrics::HAIRLINE, t.border),
        );
        gap = metrics::SPACE_12;
    }
    let mut space = |ui: &mut Ui| ui.add_space(std::mem::replace(&mut gap, metrics::SPACE_8));
    // What differs from the last good cut: only a hint.
    let recalls = &open.recall;
    if !recalls.is_empty() {
        space(ui);
        // An HPGL cutter takes no force or speed from FlatCraft
        // (ruling X2).
        let card = if recalls
            .iter()
            .any(flatcraft_engine::recall::StepRecall::hpgl)
        {
            super::recall::USE_CHECK_CARD_HPGL
        } else {
            super::recall::USE_CHECK_CARD
        };
        use_clicked = super::recall::show(ui, t, recalls, card, use_why, false);
    }
    if !c.machine_changes.is_empty() {
        space(ui);
        ui.label(RichText::new(MACHINE_CHANGES_HEADING).color(t.text_dim));
        ui.add(
            egui::Label::new(RichText::new(Change::line(&c.machine_changes)).color(t.text)).wrap(),
        );
    }
    if let Some(blade) = &open.blade {
        space(ui);
        ui.add(egui::Label::new(RichText::new(blade.line()).color(t.warn_text)).wrap());
    }
    // The lines about the blade or pen first, easy to notice: values set
    // for another blade can spoil the cut. No frame, so "Do this now" stays
    // the loudest.
    for (i, line) in c.info.iter().enumerate() {
        space(ui);
        let ink = if i < c.tool_notes {
            t.warn_text
        } else {
            t.text_dim
        };
        ui.add(egui::Label::new(RichText::new(line).color(ink)).wrap());
    }
    space(ui);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = metrics::SPACE_8;
        {
            let connected = plug_line(&c);
            let [machine, mat, material, tool] = open.ticked.each_mut().map(Some);
            line(
                ui,
                t,
                machine,
                "Machine",
                &c.machine,
                Some(&connected),
                |ui| {
                    // A model nobody has cut with in FlatCraft yet.
                    if c.untested {
                        use super::devices::{UNTESTED, untested_card};
                        let r = ui.add(
                            egui::Label::new(
                                RichText::new(UNTESTED)
                                    .font(metrics::caption())
                                    .color(t.warn_text),
                            )
                            .sense(egui::Sense::hover()),
                        );
                        card(&r, UNTESTED, untested_card(c.send_only), None, false);
                    }
                },
            );
            let stays = c.mat_stays_loaded.then_some(MAT_STAYS);
            line(ui, t, mat, "Mat", &c.mat, stays, |ui| {
                if let Some((size, picture)) = &drawing {
                    // Whole in the narrowest panel, too.
                    let size = *size * (ui.available_width() / size.x).min(1.0);
                    let (rect, r) = ui.allocate_exact_size(size, egui::Sense::hover());
                    if let Some(picture) = picture {
                        let tex = egui::load::SizedTexture::new(picture.tex.id(), size);
                        egui::Image::from_texture(tex).paint_at(ui, rect);
                    }
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Image, true, DRAWING_NAME)
                    });
                }
            });
            // The values and where they come from ("speed 5, force 10,
            // 1 pass, blade 1 (your setting)"); an export machine
            // shows none: the other app sets them.
            let values = c
                .values
                .strip_prefix(&format!("{}: ", c.material))
                .map(str::to_string);
            // The colour is the sheet's, or the pen's for a pen step.
            let swatch = c.material_colour.map(Swatch::named);
            let (sheet, pen) = match c.tool {
                ToolLine::Blade { .. } => (swatch, None),
                ToolLine::Pen { .. } => (None, swatch),
            };
            // A mirrored cut says so, for material cut from the back.
            let numbers = match (values, flatcraft_engine::mirror::line(c.mirror)) {
                (Some(v), Some(how)) => Some(format!("{v}. {how}")),
                (v, how) => v.or_else(|| how.map(str::to_string)),
            };
            let named = in_colour(&c.material, sheet.as_ref().map(|s| s.colour));
            line_with(
                ui,
                t,
                material,
                "Material",
                (&named, sheet.as_ref()),
                (numbers.as_deref(), None),
                |ui| {
                    // What only the person can set, on the cutter's panel.
                    let Some(line) = &c.panel else { return };
                    let r = ui.add(
                        egui::Label::new(RichText::new(line).color(t.text_dim))
                            .wrap()
                            .selectable(false),
                    );
                    let (title, text) = flatcraft_engine::materials::panel_card(line);
                    card(&r, title, text, None, false);
                },
            );
            match &c.tool {
                ToolLine::Pen { name } => {
                    let colour = pen.as_ref().map(|s| format!("Colour: {}", s.material));
                    let value = name
                        .as_ref()
                        .map_or_else(|| PEN_LINE.to_string(), |n| pen_line(n));
                    line_with(
                        ui,
                        t,
                        tool,
                        "Pen",
                        (&value, None),
                        (colour.as_deref(), pen.as_ref()),
                        |_| {},
                    );
                }
                // A blade with neither a name nor a cap to turn: nothing to say.
                ToolLine::Blade { .. } if !c.names_tool => {}
                ToolLine::Blade { setting, name } => {
                    let value = blade_line(name.as_deref(), setting.as_deref());
                    // A named blade without a cap has none to turn.
                    let sub = (name.is_none() || setting.is_some()).then_some(BLADE_SUB);
                    line(ui, t, tool, "Blade", &value, sub, |_| {});
                }
            }
        }
    });
    ui.add_space(metrics::SPACE_8);
    ui.add(
        egui::Label::new(
            RichText::new(FOOTER)
                .color(t.text_dim)
                .font(metrics::secondary()),
        )
        .wrap(),
    );
    // After the area drew: a tick or a name typed in this frame counts.
    let hold = save_hold(open.offer.as_ref(), job_saving, saver_busy);
    let blocked = c.blocked.clone().or(hold.map(str::to_string));
    open.use_clicked = use_clicked && !too_soon && use_why.is_none();
    (blocked, other_way)
}

/// The start check `c` of job `id`, with the job's drawing and, between
/// steps, the colour of the step it is about (a run of the force ladder
/// has the colour of the step that holds the pattern).
fn check_of(runner: &JobRunner, id: JobId, c: Check) -> StartCheck {
    let frozen = runner.frozen(id);
    let drawing = frozen.as_ref().map(|j| Arc::clone(&j.thumbnail));
    let colour = frozen
        .as_ref()
        .filter(|_| c.reason == CheckReason::NextStep)
        .and_then(|j| j.steps.get(c.step_index))
        .map(|s| s.step.colour.0);
    let mut card = StartCheck::new(id, c, drawing).with_colour(colour);
    if let Some(job) = &frozen {
        card.writes_file = matches!(job.profile.transport, TransportSpec::File { .. });
        card.instead = again::Instead::of(job);
    }
    card
}

impl super::FlatCraftApp {
    /// What stands in the way of starting job `job` now, by the reset
    /// marks as this window knows them (they follow the file at every
    /// poll): its machine's own, and one of another machine that may reach
    /// the same plotter. So a mark cleared while the check is open gives
    /// Start back. Never call it while holding the session lock.
    fn start_blocked(&self, job: JobId) -> Option<String> {
        use flatcraft_engine::jobs::usb::{NEEDS_RESET, SENDING_ELSEWHERE, needs_reset_of};
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        // Lock order: session, then the runner.
        let machine = runner.get(job)?.machine;
        let mine = |id: &flatcraft_engine::machines::MachineId| self.devices.sending.contains(id);
        if self.devices.elsewhere.contains(&machine) {
            return Some(SENDING_ELSEWHERE.to_string());
        }
        let s = super::lock(&self.session);
        let m = s.machines.get(&machine)?;
        if m.needs_reset && !mine(&m.id) {
            return Some(NEEDS_RESET.to_string());
        }
        // Another machine with a mark that may reach the same plotter, as
        // the runner asks it at the open.
        let profile = s.profiles.plotter(&m.profile_id).ok()?;
        let others: Vec<_> = s
            .machines
            .list
            .iter()
            .filter(|o| o.id != m.id && o.needs_reset && !mine(&o.id))
            .map(|o| (o, s.profiles.plotter(&o.profile_id).ok()))
            .collect();
        if others.is_empty() {
            return None;
        }
        // Lock order: session, then the watch. No listing runs here.
        let watch = flatcraft_engine::devices::lock(&s.devices);
        // A plotter that is not there now: the start says so itself.
        let found = watch.plotter_for(m, &profile).ok()?;
        let reaching: Vec<_> = others
            .iter()
            .filter(|(o, p)| watch.may_be_plotter_of(o, p.as_ref(), &found))
            .map(|(o, _)| *o)
            .collect();
        if reaching
            .iter()
            .any(|o| self.devices.elsewhere.contains(&o.id))
        {
            return Some(SENDING_ELSEWHERE.to_string());
        }
        reaching.first().map(|o| needs_reset_of(&o.name))
    }

    /// What the start check `c` of job `id` offers about saving the
    /// person's design (see [`OfferNow`]): nothing but at the check of the
    /// first step (a start, or after a failure). The area and the
    /// "changed after Send" note need "Offer to save"; a design saved
    /// meanwhile exactly as clicked is noted on the job with it on or off.
    /// Asked on every frame of Jobs, so it never reads the disk. Never
    /// call it while holding the session lock.
    fn job_offer(&self, id: JobId, c: &Check) -> OfferNow {
        let nothing = OfferNow::default();
        let first = c.step_index == 0
            && matches!(c.reason, CheckReason::Start | CheckReason::AfterFailure(_));
        if !first {
            return nothing;
        }
        let s = super::lock(&self.session);
        // Lock order: the session, then the runner.
        let runner = Arc::clone(&s.jobs);
        let Some(job) = runner.frozen(id) else {
            return nothing;
        };
        let live = job
            .at_click
            .and_then(|at| s.doc_index(at.doc_id).ok())
            .map(|i| &s.docs[i]);
        let area = |area| OfferNow {
            area: Some(area),
            ..OfferNow::default()
        };
        match job_offer(&job, runner.saved_path(id).as_deref(), live) {
            JobOffer::Adopt(path) => OfferNow {
                adopt: Some(path),
                ..nothing
            },
            _ if !s.prefs.offer_save => nothing,
            JobOffer::NoFile => area(OfferFor::New),
            JobOffer::Changes(path) => area(OfferFor::Changes(path)),
            JobOffer::Changed => OfferNow {
                changed: true,
                ..nothing
            },
            JobOffer::None => nothing,
        }
    }

    /// Puts the new offer `now` on `card`. Only here the last save folder
    /// is looked at, on a thread of its own: the frame waits for the
    /// answer as long as its budget allows ([`Self::frame_deadline`]), and
    /// a later one comes with [`StartCheck::take_folder`]. Never call it
    /// while holding the session lock.
    fn take_offer(&self, card: &mut StartCheck, now: OfferNow) {
        card.changed = now.changed;
        card.adopt = now.adopt;
        card.look = None;
        card.offer = now.area.map(|area| match area {
            OfferFor::New => {
                let (last, doc_id) = {
                    let s = super::lock(&self.session);
                    let runner = Arc::clone(&s.jobs);
                    let at = runner.frozen(card.job).and_then(|j| j.at_click);
                    (s.prefs.last_save_folder.clone(), at.map(|at| at.doc_id))
                };
                let check = &self.ui.start_check.folder_check;
                card.look = last.map(|folder| FolderLook::start(check, folder));
                let name = doc_id.map(|d| self.doc_name(d)).unwrap_or_default();
                OfferState::no_file(name, None)
            }
            OfferFor::Changes(path) => {
                let day = today((self.wall_clock)(), &jiff::tz::TimeZone::system());
                OfferState::changes(path, day)
            }
        });
        card.take_folder(self.frame_deadline());
    }

    /// The start check `c` of job `id`, as [`check_of`] builds it, with
    /// what it offers about saving.
    fn build_check(&self, runner: &JobRunner, id: JobId, c: Check) -> StartCheck {
        let offer = self.job_offer(id, &c);
        let name = self.tab_name(runner, id, &c);
        let mut card = check_of(runner, id, c).with_name(name);
        self.take_offer(&mut card, offer);
        self.with_recall(card)
    }

    /// The tab's name of the design of job `id` when the job has no file
    /// name of its own (the design had no file and nobody named the job),
    /// so the title names it as the tab and the save area do: "Untitled 1",
    /// "Untitled 1-selection" for Send selected only. `None` while the job
    /// has its own name or the tab is closed. Never call it while holding
    /// the session lock.
    fn tab_name(&self, runner: &JobRunner, id: JobId, c: &Check) -> Option<String> {
        let job = runner.frozen(id)?;
        self.tab_name_of(&job, &c.job)
    }

    /// Fills `recall` of `check`: on a Start or AfterFailure check every
    /// step of the frozen job, on NextStep or Resume its own step, against
    /// the last good cut on the job's machine. An HPGL job's steps compare
    /// no force, and speed only as the `VS` of the preset its bytes were
    /// made for (ruling X2). Never call it while holding the session lock.
    pub(crate) fn with_recall(&self, mut check: StartCheck) -> StartCheck {
        use flatcraft_device::Protocol;
        use flatcraft_engine::cutlog::CutLanguage;
        // The runner first, with the session lock released; the session
        // after, for the cut log and the blade names.
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        let Some(job) = runner.frozen(check.job) else {
            return check;
        };
        let (language, hpgl_speed) = match job.made_for().protocol {
            Protocol::Hpgl { speed, .. } => (CutLanguage::Hpgl, speed),
            _ => (CutLanguage::Gpgl, None),
        };
        let steps: Vec<_> = match check.check.reason {
            CheckReason::Start | CheckReason::AfterFailure(_) => job.steps.iter().collect(),
            CheckReason::NextStep | CheckReason::Resume => {
                job.steps.get(check.check.step_index).into_iter().collect()
            }
            CheckReason::Folder => Vec::new(),
        };
        let now: Vec<StepNow> = steps
            .into_iter()
            .filter_map(StepNow::from_frozen)
            .map(|n| StepNow {
                language,
                hpgl_speed,
                ..n
            })
            .collect();
        if now.is_empty() {
            return check;
        }
        let s = super::lock(&self.session);
        let log = s.cut_log();
        let name = |id: &str| s.blade_name(Some(&job.machine), id);
        if let Some(here) = s.cuts_of(&job.profile, Some(&job.machine)) {
            check.recall = flatcraft_engine::recall::recall(&log, &here, &now, &name);
        }
        check
    }

    /// Why "Use those" of the open check `open` is dimmed now (the first
    /// that applies): a job run again, an agent's job, a one-off, a job between steps or
    /// another job of the document running, the document closed, changed
    /// after Send or being saved, a blade that differs, nothing to put back
    /// (only an HPGL preset's VS differs). Never call it while holding the
    /// session lock.
    fn use_why(&self, open: &StartCheck) -> Option<&'static str> {
        use super::recall as r;
        if open.recall.is_empty() {
            return None;
        }
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        let job = runner.frozen(open.job)?;
        if job.again.is_some() {
            return Some(r::AGAIN_WHY);
        }
        if job.is_joined() {
            return Some(r::JOINED_WHY);
        }
        if job.origin == Origin::Agent {
            return Some(r::AGENT_JOB_WHY);
        }
        if !job.tests_alone.is_empty() || self.sends.one_off(open.job) {
            return Some(r::ONE_OFF_WHY);
        }
        let between = matches!(
            open.check.reason,
            CheckReason::NextStep | CheckReason::Resume
        );
        if between {
            return Some(r::RUNNING_WHY);
        }
        let Some(at) = job.at_click else {
            return Some(r::DOC_CLOSED_WHY);
        };
        if doc_job_runs(&runner, at.doc_id, Some(open.job)) {
            return Some(r::RUNNING_WHY);
        }
        let revision = {
            let s = super::lock(&self.session);
            s.doc_index(at.doc_id).ok().map(|i| s.docs[i].revision())
        };
        match revision {
            None => return Some(r::DOC_CLOSED_WHY),
            Some(rev) if rev != at.revision => return Some(r::CHANGED_WHY),
            Some(_) => {}
        }
        if open.saving() || open.job_saving {
            return Some(r::SAVING_WHY);
        }
        if blade_differs(&open.recall) {
            return Some(r::BLADE_DIFFERS_WHY);
        }
        // Only the preset's VS differs (HPGL): no value of a step goes back.
        use_params(&open.recall)
            .is_none()
            .then_some(r::USE_PRESET_WHY)
    }

    /// Why the Plan panel's "Use those" for the document `doc_id` is dimmed
    /// now (the first that applies): a job of the document runs, pauses or
    /// waits between steps; a job of the document was frozen at its click
    /// and has not started (see [`Self::doc_job_holds`]); a blade differs; nothing to put back (only an
    /// HPGL preset's VS differs). Never call it while holding the session
    /// lock.
    pub(crate) fn recall_use_why(
        &self,
        doc_id: u64,
        recall: &[StepRecall],
    ) -> Option<&'static str> {
        use super::recall as r;
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        if let Some(why) = self.doc_job_holds(&runner, doc_id) {
            return Some(why);
        }
        if blade_differs(recall) {
            return Some(r::BLADE_DIFFERS_WHY);
        }
        use_params(recall).is_none().then_some(r::USE_PRESET_WHY)
    }

    /// "Use those" (see [`super::Action::UseLastGood`]), in this order, so
    /// a failure never leaves the person without a job:
    /// 1. `params` go onto the document `doc_id` as one `steps.apply` (one
    ///    undo step); refused, an error toast says why and nothing else
    ///    happens.
    /// 2. With `job`: the document is sent again to that job's machine,
    ///    whatever Send's rest; refused, an error toast says why and the
    ///    old job keeps waiting at its check (the values stay, one Undo
    ///    away).
    /// 3. Only once the new job is queued for planning, the old check
    ///    closes and the old job is forgotten and cancelled, with no toast.
    ///    A planning failure of the new job then leaves no waiting job; the
    ///    values stay on the design, so Send works again.
    ///
    /// With `job`, nothing happens unless it is the person's job and waits
    /// at the check of its first step (a start, or after a failure): an
    /// agent's job and a job between steps keep their values. Without
    /// `job` (the Plan panel), nothing is applied while a job of the
    /// document runs or waits at a check: an error toast says why, as the
    /// panel's dimmed button does.
    ///
    /// Never call it while holding the session lock.
    pub(crate) fn use_last_good(
        &mut self,
        ctx: &egui::Context,
        job: Option<JobId>,
        doc_id: u64,
        params: serde_json::Value,
    ) {
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        // The click came from a frame drawn before: the job must still
        // wait for the design as it was sent.
        if let Some(job) = job {
            let waits = runner.get(job).is_some_and(|v| {
                matches!(&v.state, JobState::Waiting(c)
                    if matches!(c.reason, CheckReason::Start | CheckReason::AfterFailure(_)))
            });
            let frozen = runner.frozen(job);
            if frozen.as_ref().is_none_or(|f| f.origin != Origin::User) {
                return;
            }
            let at = frozen.and_then(|f| f.at_click);
            let current = {
                let s = super::lock(&self.session);
                s.doc_index(doc_id).ok().map(|i| s.docs[i].revision())
            };
            if !waits {
                return;
            }
            if at.is_none_or(|a| a.doc_id != doc_id || Some(a.revision) != current) {
                self.toast(Toast::error(super::recall::CHANGED_WHY));
                return;
            }
        }
        // The Plan panel's click came from a frame drawn before: a job of
        // the document may have started or come to its check since.
        if job.is_none()
            && let Some(why) = self.doc_job_holds(&runner, doc_id)
        {
            self.toast(Toast::error(why));
            return;
        }
        let applied =
            super::lock(&self.session).execute_in(doc_id, "steps.apply", params, Origin::User);
        if let Err(e) = applied {
            self.toast(Toast::error(super::person_text(&e)));
            return;
        }
        let Some(job) = job else {
            return;
        };
        let Some(machine) = runner.get(job).map(|v| v.machine) else {
            return;
        };
        // The send needs its document active: the check is about it.
        if super::lock(&self.session).doc().id() != doc_id {
            super::inside::leave(&mut self.ui.prepare);
            let switched = super::lock(&self.session).execute(
                "document.switch",
                serde_json::json!({ "doc_id": doc_id }),
                Origin::User,
            );
            if let Err(e) = switched {
                self.toast(Toast::error(super::person_text(&e)));
                return;
            }
        }
        let (plotter_id, material) = {
            let s = super::lock(&self.session);
            let d = &s.doc().document;
            (d.job.plotter_id.clone(), super::active_material(d))
        };
        super::lock(&self.session).pick_machine(doc_id, Some(machine));
        match self.queue_send(doc_id, &plotter_id) {
            Ok(new) => {
                self.ui.start_check.cards.retain(|c| c.job != job);
                self.sends.forget(job);
                runner.cancel(job);
                self.follow_send(ctx, new, doc_id, Some(material), false);
            }
            Err(e) => self.toast(Toast::error(super::person_text(&e))),
        }
    }

    /// Keeps one card per job that waits at its start check, in the
    /// runner's order: a card stays (with what the person ticked, typed
    /// and picked) while its job waits at the same check, a new check gets
    /// a new card, and a card goes with its wait. In Jobs, every frame,
    /// each card learns what holds its start back now (a reset mark, a
    /// save, the Simulator), why its "Use those" and "Use these settings
    /// instead" are dimmed, and its machine's mark.
    /// Never call it while holding the session lock.
    pub(crate) fn pump_start_checks(&mut self, ctx: &egui::Context) {
        let (runner, has_ui) = {
            let s = super::lock(&self.session);
            (Arc::clone(&s.jobs), s.has_ui)
        };
        if !has_ui {
            self.ui.start_check.cards.clear();
            self.ui.start_check.folder_waits = false;
            self.ui.prepare.panels.jobs_wait = false;
            return;
        }
        let revision = runner.revision();
        if self.ui.start_check.scanned != Some(revision) {
            self.ui.start_check.scanned = Some(revision);
            let jobs = runner.jobs();
            self.ui.start_check.folder_waits = jobs
                .iter()
                .any(|j| matches!(&j.state, JobState::Waiting(c) if !is_start_check(c)));
            let waits: Vec<(JobId, Check)> = jobs
                .into_iter()
                .filter_map(|j| match j.state {
                    JobState::Waiting(c) if is_start_check(&c) => Some((j.id, c)),
                    _ => None,
                })
                .collect();
            let mut old: HashMap<Key, StartCheck> = std::mem::take(&mut self.ui.start_check.cards)
                .into_iter()
                .map(|c| (c.key(), c))
                .collect();
            let mut new = Vec::new();
            let cards: Vec<StartCheck> = waits
                .into_iter()
                .map(|(id, c)| {
                    let k = key(id, &c);
                    // The job asks again, because its preset or the tool in
                    // the machine changed: what the person saw and did on the
                    // card belongs to the check of before.
                    let same = |o: &StartCheck| o.check.number == c.number;
                    old.remove(&k).filter(same).unwrap_or_else(|| {
                        new.push(k);
                        self.build_check(&runner, id, c)
                    })
                })
                .collect();
            let sc = &mut self.ui.start_check;
            sc.cards = cards;
            for k in &new {
                sc.unseen(k);
                sc.folded.remove(k);
            }
            sc.prune();
        }
        // What the person has to press (a card, or "Pick a folder") is in the
        // Jobs panel.
        let sc = &self.ui.start_check;
        self.ui.prepare.panels.jobs_wait = !sc.cards.is_empty() || sc.folder_waits;
        // A simulated job's next step waits until the Jobs preview played
        // the step before, or nobody watched it (`pump_sim_jobs`).
        for i in 0..self.ui.start_check.cards.len() {
            let job = self.ui.start_check.cards[i].job;
            self.ui.start_check.cards[i].hold = self.sim_holds(job).then_some(SIM_HOLD);
        }
        // A disk that did not answer in the frame that asked it.
        let now = Instant::now();
        let mut looks = false;
        for card in &mut self.ui.start_check.cards {
            looks |= card.take_folder(now);
        }
        if looks {
            ctx.request_repaint_after(LOOK_AGAIN);
        }
        // The rest only shows on the cards, in Jobs.
        if self.ui.workspace != super::Workspace::Jobs {
            return;
        }
        for i in 0..self.ui.start_check.cards.len() {
            let job = self.ui.start_check.cards[i].job;
            let blocked = self.start_blocked(job);
            // This job's save, from the press of Start (the saver) until
            // the engine's mark ends; another job's save holds only a save.
            let job_saving = runner.is_saving(job) || self.saver.saving_for(job);
            let saver_busy = self.saver.busy() && !self.saver.saving_for(job);
            let mark = self.card_mark(&runner, job);
            let blade = runner
                .frozen(job)
                .and_then(|j| super::lock(&self.session).blade_of_job(&j));
            self.ui.start_check.cards[i].blade = blade;
            // The design may have changed or been saved since the card was
            // built (the person went to edit it): the save area follows,
            // and keeps what the person typed while it offers the same.
            if !self.ui.start_check.cards[i].saving() {
                let now = self.job_offer(job, &self.ui.start_check.cards[i].check);
                if !self.ui.start_check.cards[i].offers(&now) {
                    let mut card = self.ui.start_check.cards.remove(i);
                    self.take_offer(&mut card, now);
                    self.ui.start_check.cards.insert(i, card);
                }
            }
            let card = &mut self.ui.start_check.cards[i];
            card.check.blocked = blocked;
            card.job_saving = job_saving && !card.saving();
            card.saver_busy = saver_busy && !card.saving();
            card.mark = mark;
            let use_why = self.use_why(&self.ui.start_check.cards[i]);
            self.ui.start_check.cards[i].use_why = use_why;
        }
        self.pump_use_instead(ctx);
    }

    /// The mark of the machine of job `job` as its card shows it: the
    /// Machines panel's rule ([`super::machines_panel::shown_mark`]).
    /// Never call it while holding the session lock.
    fn card_mark(&self, runner: &JobRunner, job: JobId) -> Option<super::machines_panel::Marked> {
        use flatcraft_engine::machines::MarkKind;
        let machine = runner.get(job)?.machine;
        let s = super::lock(&self.session);
        let m = s.machines.get(&machine)?;
        let sending = self.devices.sending.contains(&m.id);
        let elsewhere = self.devices.elsewhere.contains(&m.id);
        let mark = super::machines_panel::shown_mark(m, sending, elsewhere)?;
        // Lock order: session, watch.
        let back_again = mark == MarkKind::PowerCycle
            && flatcraft_engine::devices::lock(&s.devices).seen_away_and_back(m);
        Some(super::machines_panel::Marked {
            id: m.id.clone(),
            name: m.name.clone(),
            mark,
            back_again,
        })
    }

    /// "Pick a folder..." in a save area, on a start check card or above Send
    /// in Prepare: the picker opens after the frame drew. The folder goes to
    /// the area that asked; Cancel keeps the one there was. Returns whether a
    /// button was clicked.
    fn pick_save_folders(&mut self) -> bool {
        /// Whose save area it is.
        enum Area {
            Card(JobId),
            Design(u64),
        }
        let cards = self.ui.start_check.cards.iter_mut();
        let cards = cards.filter_map(|c| Some((Area::Card(c.job), c.offer.as_mut()?)));
        let designs = self.ui.cut.offers_mut().map(|(d, o)| (Area::Design(d), o));
        let asked: Vec<(Area, Option<PathBuf>)> = cards
            .chain(designs)
            .filter_map(|(area, o)| o.take_pick().then(|| (area, o.folder.clone())))
            .collect();
        for (area, start) in &asked {
            let req = FileRequest {
                title: PICKER_TITLE.to_string(),
                directory: super::sends::start_dir(start.as_deref(), self.documents_dir.as_deref()),
                ..FileRequest::default()
            };
            let Some(dir) = self.files.pick_folder(&req) else {
                continue;
            };
            let offer = match area {
                Area::Card(job) => {
                    let card = self.ui.start_check.card_mut(*job);
                    card.and_then(|c| c.offer.as_mut())
                }
                Area::Design(doc) => self.ui.cut.offer_of(*doc),
            };
            if let Some(offer) = offer {
                offer.folder = Some(dir);
            }
        }
        !asked.is_empty()
    }

    /// Does what the person did on the cards and the Jobs bar in this
    /// frame: a mark's button, "Use those", "Pick a folder...", then the
    /// answers. An answer counts only while its card still shows the
    /// check the job waits at.
    pub(crate) fn start_check_cards(&mut self, ctx: &egui::Context) {
        let marks = std::mem::take(&mut self.ui.start_check.marks);
        let answers = std::mem::take(&mut self.ui.start_check.answers);
        let mut acted = !marks.is_empty() || !answers.is_empty();
        for m in marks {
            match m {
                super::machines_panel::MarkAsk::Reset(id) => self.clear_reset_mark(&id),
                super::machines_panel::MarkAsk::Eject(id) => self.clear_eject_mark(&id),
            }
        }
        let runner: Arc<JobRunner> = Arc::clone(&super::lock(&self.session).jobs);
        // "Use those": the values of the last good cut, then a new send.
        let used = self.ui.start_check.cards.iter_mut().find_map(|c| {
            std::mem::take(&mut c.use_clicked)
                .then(|| use_params(&c.recall).map(|p| (c.job, p)))
                .flatten()
        });
        if let Some((job, params)) = used
            && let Some(at) = runner.frozen(job).and_then(|f| f.at_click)
        {
            self.use_last_good(ctx, Some(job), at.doc_id, params);
            ctx.request_repaint();
            return;
        }
        acted |= self.pick_save_folders();
        let now = (self.clock)();
        for (k, answer) in answers {
            // The card the answer was drawn for, still as it was.
            if !self.ui.start_check.cards.iter().any(|c| c.key() == k) {
                continue;
            }
            let job = k.0;
            match answer {
                // The card showed again in this frame (back in Jobs, or
                // shown again after Not now): a Start of the bar drawn
                // before it was meant for something else.
                CardAnswer::Start if self.ui.start_check.quiet(job, now) => {}
                CardAnswer::Start => self.start_or_save(ctx, &runner, job),
                CardAnswer::Stop => runner.stop(job),
                CardAnswer::NotNow => {
                    self.ui.start_check.folded.insert(k);
                    // Not now drops the start that waited for the save:
                    // the file is still written, and the person starts
                    // the job once they show the check again.
                    if let Some(offer) = self
                        .ui
                        .start_check
                        .card_mut(job)
                        .and_then(|c| c.offer.as_mut())
                    {
                        offer.saving = false;
                    }
                }
                CardAnswer::Show => {
                    self.ui.start_check.folded.remove(&k);
                }
                CardAnswer::UseSettings => self.use_settings_instead(&runner, job),
            }
        }
        if acted {
            ctx.request_repaint();
        }
    }

    /// The start button of the card of `job`: saves the design first when
    /// the area says so (the card stays meanwhile and the job starts once
    /// the file is written, see [`Self::pump_saves`]), else starts the job
    /// now. Nothing while its start waits for something.
    fn start_or_save(&mut self, ctx: &egui::Context, runner: &JobRunner, job: JobId) {
        let Some(card) = self.ui.start_check.card_mut(job) else {
            return;
        };
        // Checked before the target: a ticked box without a folder has no
        // target, and must never start without saving.
        if card.save_hold().is_some() || card.hold.is_some() || card.check.blocked.is_some() {
            return;
        }
        let c = card.check.clone();
        if let Some(target) = card.offer.as_ref().and_then(OfferState::target) {
            let after = After::Start {
                job,
                number: c.number,
                step_index: c.step_index,
                reason: c.reason.clone(),
            };
            let work = SaveWork::ForJob { job, target };
            let started = self.saver.start(ctx, &self.session, work, after);
            if let Some(offer) = self
                .ui
                .start_check
                .card_mut(job)
                .and_then(|c| c.offer.as_mut())
                && started
            {
                offer.saving = true;
                offer.error = None;
            }
            return;
        }
        // Saved meanwhile exactly as clicked: the job names that file.
        if let Some(path) = card.adopt.take()
            && let Err(e) = runner.note_saved(job, path, Origin::User)
        {
            // The job goes on with its frozen path; only the entry misses
            // the file.
            eprintln!(
                "warning: the saved file was not noted on job {}: {e}",
                job.0
            );
        }
        self.start_job(
            runner,
            job,
            (c.number, c.step_index),
            &c.reason,
            &c.changed_since,
        );
    }

    /// The person's start of job `job` at its check `number` of the step
    /// `step_index` for `reason`
    /// that showed `lines` of what changed on the machine: with other lines
    /// by now nothing starts and the new card shows.
    pub(in crate::ui) fn start_job(
        &mut self,
        runner: &JobRunner,
        job: JobId,
        (number, step_index): (u64, usize),
        reason: &CheckReason,
        lines: &[String],
    ) {
        // Asked now: the card can be of a frame long ago, when a save ends
        // away from Jobs.
        let asked = runner.frozen(job).filter(|frozen| {
            let blade = super::lock(&self.session).blade_of_job(frozen);
            matches!(blade, Some(BladeOfJob::NotKnown { .. }))
        });
        let started = if lines.is_empty() {
            runner.start_if(job, number, step_index, reason, Origin::User, false)
        } else {
            runner.start_as_then(job, number, step_index, reason, lines, Origin::User)
        };
        match started {
            // Gone at once: no second press reaches it before the next
            // look at the runner.
            Ok(()) => {
                self.ui.start_check.cards.retain(|c| c.job != job);
                if let Some(frozen) = asked {
                    self.blade_passed_by(&frozen.machine);
                }
            }
            // The job waits at another check than the one shown: show that
            // one, with its quiet moment.
            Err(CommandError::Refused(why)) if why == OTHER_CHECK => {
                if let Some(JobState::Waiting(c)) = runner.get(job).map(|j| j.state)
                    && is_start_check(&c)
                {
                    let check = self.build_check(runner, job, c);
                    let k = check.key();
                    let sc = &mut self.ui.start_check;
                    match sc.cards.iter_mut().find(|o| o.job == job) {
                        Some(old) => *old = check,
                        None => sc.cards.push(check),
                    }
                    sc.unseen(&k);
                    sc.prune();
                }
            }
            Err(e) => self.toast(Toast::error(super::person_text(&e))),
        }
    }

    /// Takes the finished save of the [`super::save_offer::Saver`] and does
    /// what follows it. Every frame calls it.
    pub(crate) fn pump_saves(&mut self, ctx: &egui::Context) {
        let Some((after, saved)) = self.saver.poll() else {
            return;
        };
        match after {
            After::Start {
                job,
                number,
                step_index,
                reason,
            } => self.saved_for_start(job, (number, step_index), &reason, saved),
            After::Send { doc_id, material } => self.saved_for_send(ctx, doc_id, material, saved),
        }
        ctx.request_repaint();
    }

    /// The save before a send of `doc_id` to a file machine: written, the
    /// queued send is followed like any send of the window; else the area
    /// above Send says why, with the way to send without saving, and
    /// nothing was queued. Send is back either way.
    fn saved_for_send(
        &mut self,
        ctx: &egui::Context,
        doc_id: u64,
        material: Option<String>,
        saved: Saved,
    ) {
        if self.ui.cut.saving == Some(doc_id) {
            self.ui.cut.saving = None;
        }
        let offer = self.ui.cut.offer_of(doc_id);
        match saved {
            Ok((id, path)) => {
                if let Some(offer) = offer {
                    offer.saving = false;
                    offer.error = None;
                }
                // The "Saved" message, the recent list and the last folder.
                self.saved(&serde_json::json!({ "path": path }));
                if let Some(id) = id {
                    self.ui.cut.last_job.insert(doc_id, id);
                    // A file machine's job: it has no start check, so
                    // whether it was a one-off matters to nobody.
                    self.sends.watch(super::sends::Pending {
                        id,
                        doc_id: Some(doc_id),
                        material,
                        only: false,
                    });
                    self.pump_sends(ctx);
                }
            }
            // The send itself was refused before anything was written
            // (another tab became active, or the plotter changed, a
            // moment after the click): said as a send's refusal, with no
            // save way-out.
            Err(CommandError::Refused(m)) if send_refusal(&m) => {
                if let Some(offer) = offer {
                    offer.saving = false;
                    offer.error = None;
                }
                self.toast(Toast::error(m));
            }
            Err(e) => {
                let why = save_why(&e);
                match offer {
                    Some(offer) => {
                        let way_out = if offer.file.is_none() {
                            WAY_OUT_FILE_NEW
                        } else {
                            WAY_OUT_FILE_CHANGES
                        };
                        offer.saving = false;
                        offer.error = Some(save_failed(&why, way_out));
                    }
                    // The document was closed meanwhile: only why.
                    None => self.toast(Toast::error(save_failed(&why, ""))),
                }
            }
        }
    }

    /// The save the start check of job `job` ran before its start: written,
    /// the job starts if its check still waits for it; else the area says
    /// why, with the way to start without saving.
    fn saved_for_start(
        &mut self,
        job: JobId,
        at: (u64, usize),
        reason: &CheckReason,
        saved: Saved,
    ) {
        let runner: Arc<JobRunner> = Arc::clone(&super::lock(&self.session).jobs);
        match saved {
            Ok((_, path)) => {
                // The "Saved" message, the recent list and the last folder.
                self.saved(&serde_json::json!({ "path": path }));
                let Some(card) = self.ui.start_check.card(job) else {
                    // The job ended: nothing starts, and the job keeps the
                    // file noted.
                    return;
                };
                // Its own save, and the person did not fold it with "Not
                // now" meanwhile: the job starts. Else the card offers what
                // is left now (the file is noted on the job), and the
                // person starts it.
                let go = card.saving() && !self.ui.start_check.folded(job);
                let c = card.check.clone();
                let now = self.job_offer(job, &c);
                if let Some(i) = self.ui.start_check.cards.iter().position(|c| c.job == job) {
                    let mut card = self.ui.start_check.cards.remove(i);
                    self.take_offer(&mut card, now);
                    self.ui.start_check.cards.insert(i, card);
                }
                if go {
                    // A job with a design to save repeats none.
                    self.start_job(&runner, job, at, reason, &[]);
                }
            }
            Err(e) => {
                let open = self
                    .ui
                    .start_check
                    .card_mut(job)
                    .and_then(|o| o.offer.as_mut());
                let why = save_why(&e);
                match open {
                    Some(offer) => {
                        let way_out = if offer.file.is_none() {
                            WAY_OUT_KNIFE_NEW
                        } else {
                            WAY_OUT_KNIFE_CHANGES
                        };
                        offer.saving = false;
                        offer.error = Some(save_failed(&why, way_out));
                    }
                    // No card to untick or pick in (the job was stopped):
                    // only why.
                    None => self.toast(Toast::error(save_failed(&why, ""))),
                }
            }
        }
    }
}

/// True for a refusal of the window's send click itself
/// ([`flatcraft_engine::unlocked::queue_window_send_saving`] checks it
/// before it writes): nothing was saved.
fn send_refusal(m: &str) -> bool {
    use flatcraft_engine::unlocked::{PLOTTER_CHANGED, SEND_NOT_ACTIVE};
    m == SEND_NOT_ACTIVE || m == PLOTTER_CHANGED
}

impl super::FlatCraftApp {
    /// [`Self::doc_job_holds`] with the session's runner: why the
    /// Journal's Use these settings and Make it again must not change the
    /// document `doc_id` now, with the Plan panel's reasons. Never call it
    /// while holding the session lock.
    pub(crate) fn doc_job_holds_now(&self, doc_id: u64) -> Option<&'static str> {
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        self.doc_job_holds(&runner, doc_id)
    }

    /// Why the Plan panel's "Use those" must not change the document
    /// `doc_id` now: a job of it runs, is paused or waits between steps
    /// ([`super::recall::RUNNING_WHY`]); or a job of it was frozen at its
    /// click and has not started: in line, waiting for a folder, or at the
    /// check of its first step (a start or after a failure). For such a
    /// job the reason says whose it is or where it waits: an agent's job
    /// ([`super::recall::WAITING_AGENT_WHY`]), a one-off
    /// ([`super::recall::WAITING_PART_WHY`]), else the person's own job: at its
    /// check ([`super::recall::WAITING_CHECK_WHY`]), in line
    /// ([`super::recall::WAITING_LINE_WHY`]) or waiting for a folder
    /// ([`super::recall::WAITING_FOLDER_WHY`]).
    /// With several such jobs, the person's own one wins: that is the one
    /// the person can act on.
    fn doc_job_holds(&self, runner: &JobRunner, doc_id: u64) -> Option<&'static str> {
        use super::recall as r;
        if doc_job_runs(runner, doc_id, None) {
            return Some(r::RUNNING_WHY);
        }
        let mut why = None;
        for j in runner.jobs() {
            // The person's own job's reason: where it waits.
            let own = match &j.state {
                JobState::Queued => r::WAITING_LINE_WHY,
                JobState::Waiting(c) => match c.reason {
                    CheckReason::Start | CheckReason::AfterFailure(_) => r::WAITING_CHECK_WHY,
                    CheckReason::Folder => r::WAITING_FOLDER_WHY,
                    CheckReason::NextStep | CheckReason::Resume => continue,
                },
                _ => continue,
            };
            let Some(frozen) = runner.frozen(j.id) else {
                continue;
            };
            if frozen.at_click.is_none_or(|a| a.doc_id != doc_id) {
                continue;
            }
            if frozen.origin == Origin::Agent {
                why = why.or(Some(r::WAITING_AGENT_WHY));
            } else if !frozen.tests_alone.is_empty() || self.sends.one_off(j.id) {
                why = why.or(Some(r::WAITING_PART_WHY));
            } else {
                return Some(own);
            }
        }
        why
    }
}

/// True when a job of the document `doc_id` other than `except` runs, is
/// paused or waits between steps (at its next step or a resume): its
/// values must not change under it.
fn doc_job_runs(runner: &JobRunner, doc_id: u64, except: Option<JobId>) -> bool {
    runner.jobs().into_iter().any(|j| {
        let running = match &j.state {
            JobState::Running { .. } | JobState::Paused { .. } => true,
            JobState::Waiting(c) => {
                matches!(c.reason, CheckReason::NextStep | CheckReason::Resume)
            }
            _ => false,
        };
        Some(j.id) != except
            && running
            && runner
                .frozen(j.id)
                .and_then(|f| f.at_click)
                .is_some_and(|a| a.doc_id == doc_id)
    })
}
