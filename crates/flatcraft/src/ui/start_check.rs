//! The start check: before a knife (or pen) moves on a machine, the
//! person checks that the machine is set up like the job needs: machine,
//! mat, material and blade (or pen), each with an optional tick box, the
//! mat drawn with the job's shapes where they will be cut, what the
//! person does by hand since the last job or step in one amber box (the
//! step's note first), and what FlatCraft changes on its own.
//!
//! Shown for the first job on any machine that waits at its check
//! (`JobState::Waiting` for a start, the next step, a resume or after a
//! failure; never for a folder wait, which the folder picker answers in
//! [`super::sends`]). One check at a time. An agent's knife job waits
//! here too: the person's click on the start button lets it go
//! (`JobRunner::start` with `Origin::User`), or the agent's `jobs.start`
//! while the person turned on "Allow agents to start cuts". "Not now" keeps the job
//! waiting and leaves a message with a button that opens the check
//! again. Never shown in a session without a window. Enter and Escape
//! are "Not now"; the start button takes a click, and a check that opened
//! by itself ignores clicks and keys for its first [`QUIET`].
//! No "Queued." message is shown for a job that goes straight to its
//! check.
//!
//! The check of a job's first step (a start, or after a failure) also
//! offers to save the person's design first ([`super::save_offer`]): a
//! design without a file gets a tick box, a name and a folder, one with
//! unsaved changes gets three choices, and one that changed after Send a
//! note. The save runs on the [`super::save_offer::Saver`]; the check
//! stays open meanwhile and the job starts once the file is written
//! ([`super::FlatCraftApp::pump_saves`]). "Not now" stays available, and
//! then nothing starts. An Enter that ends typing in the name field is no
//! answer.
//!
//! When a step differs from the last good cut of its material on the
//! job's plotter, a card names what differs ([`super::recall`]); its "Use
//! those" puts the good values on the design and sends it again, and this
//! job is cancelled once the new one is queued.
//!
//! The runner is only called with the session lock released.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use egui::{RichText, Ui};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::JobRunner;
use flatcraft_engine::jobs::runner::OTHER_CHECK;
use flatcraft_engine::jobs::state::{Change, Check, CheckReason, JobState, ToolLine};
use flatcraft_engine::recall::{StepNow, StepRecall, blade_differs, use_params};
use flatcraft_engine::save_offer::{JobOffer, job_offer};
use flatcraft_engine::session::CommandError;
use flatcraft_engine::session::Origin;

use super::dialog::{Answer, Dialog, Kind};
use super::files::FileRequest;
use super::groups::card;
use super::inspector::blocks::{Tone, tone_card};
use super::metrics;
use super::save_offer::{
    After, OfferState, PICKER_TITLE, SAVE_BUSY, SAVING_WHY, SaveWork, Saved, WAY_OUT_FILE_CHANGES,
    WAY_OUT_FILE_NEW, WAY_OUT_KNIFE_CHANGES, WAY_OUT_KNIFE_NEW, Where, changed_note, save_failed,
    save_why, today,
};
use super::settings::set_name;
use super::theme::Tokens;
use super::toasts::{Toast, ToastAction};

/// The lead of a first start and of a resume.
pub const LEAD: &str = "Check that the machine is set up like this before the knife moves.";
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
/// Under the lines.
pub const FOOTER: &str = "Ticking the boxes is optional; they are there to help.";
/// The button that keeps the job waiting.
pub const NOT_NOW: &str = "Not now";
/// The button that ends the job (between steps, at a resume, after a
/// failure).
pub const STOP_JOB: &str = "Stop the job";
/// The accessible name of the mat drawing.
pub const DRAWING_NAME: &str = "The mat with the job's shapes";
/// The button of the message after "Not now".
pub const OPEN_AGAIN: &str = "Open the start check";
/// The hover card of [`OPEN_AGAIN`].
pub const OPEN_AGAIN_CARD: &str = "Opens the start check of this job again: what to set up on the machine, and the button that starts it.";
/// The hover card of [`NOT_NOW`].
pub const NOT_NOW_HINT: &str = "Closes this check and starts nothing. The job keeps waiting, and the jobs behind it on this machine wait too. The message at the bottom of the window opens the check again.";
/// The hover card of [`STOP_JOB`].
pub const STOP_HINT: &str = "Ends the whole job here. The steps that did not run yet are dropped, and nothing more is sent for this job.";
/// The hover card of a tick box.
pub const TICK_HINT: &str = "Tick it once this is right on your machine. Ticking is optional: it only helps you keep track, and the start button works without it.";
/// The line under the test machine's name: it moves nothing and is
/// always ready.
pub const TEST_MACHINE_LINE: &str = "Test machine, ready";

/// The start check's [`Dialog::id`].
pub const DIALOG_ID: &str = "start-check";

/// How long a check that opened by itself ignores clicks and keys: a
/// click or key meant for something else never answers it.
pub const QUIET: std::time::Duration = std::time::Duration::from_millis(500);
/// The largest side of the mat drawing, in points.
pub const DRAWING: f32 = 160.0;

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
    match (&c.reason, &c.tool) {
        (_, ToolLine::Pen) => "Start drawing".into(),
        (CheckReason::NextStep, _) => format!("Start step {}", c.step_index + 1),
        _ => "Start cutting".into(),
    }
}

/// The hover card of the filled button of `c`.
pub fn start_hint(c: &Check) -> &'static str {
    match c.tool {
        ToolLine::Pen => {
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

/// The message after "Not now".
pub fn waits(job: &str, machine: &str) -> String {
    format!("\"{job}\" waits for you on {machine}.")
}

/// True for a check the start check answers (not a folder wait).
pub fn is_start_check(c: &Check) -> bool {
    c.reason != CheckReason::Folder
}

/// Which check of a job: the same job waits again at a later step or a
/// resume, and that check shows again.
pub(crate) type Key = (JobId, usize, &'static str);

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

/// The open start check.
pub struct StartCheck {
    pub job: JobId,
    pub check: Check,
    /// The name the title gives the job: the tab's name of the design
    /// when the job has no file name of its own (the save area under the
    /// title names it the same way); `None` keeps the job's own name.
    pub name: Option<String>,
    /// The colour of the step it is about (`Tokens::step_colours`), a dot
    /// before the head of the card between steps; `None` shows no dot.
    pub colour: Option<u8>,
    /// The tick boxes: machine, mat, material, blade or pen.
    pub ticked: [bool; 4],
    /// When it opened by itself (not from a button), by the window's
    /// clock: it ignores clicks and keys for [`QUIET`] from then.
    pub opened_by_itself: Option<std::time::Instant>,
    /// The save area: the person's design has no file or unsaved changes
    /// (only at the check of the first step, with "Offer to save" on).
    pub offer: Option<OfferState>,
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
    /// The job's thumbnail (PNG): the mat with the sheet and the shapes.
    drawing: Option<Arc<Vec<u8>>>,
    texture: Option<egui::TextureHandle>,
}

/// What the start check of a job offers about saving its design: the
/// area, the "changed after Send" note, and a file saved meanwhile (see
/// [`super::FlatCraftApp::job_offer_state`]).
pub type OfferOf = (Option<OfferState>, bool, Option<PathBuf>);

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
            opened_by_itself: None,
            offer: None,
            changed: false,
            adopt: None,
            job_saving: false,
            saver_busy: false,
            recall: Vec::new(),
            use_why: None,
            use_clicked: false,
            drawing: drawing.filter(|d| !d.is_empty()),
            texture: None,
        }
    }

    /// The title of this check (see [`StartCheck::name`]).
    pub fn title(&self) -> String {
        title_as(&self.check, self.name.as_deref().unwrap_or(&self.check.job))
    }

    /// Names the job `name` in the title (see [`StartCheck::name`]).
    pub fn with_name(mut self, name: Option<String>) -> Self {
        self.name = name;
        self
    }

    /// With what the check offers about saving (see [`OfferOf`]).
    pub fn with_offer(mut self, (offer, changed, adopt): OfferOf) -> Self {
        self.offer = offer;
        self.changed = changed;
        self.adopt = adopt;
        self
    }

    /// Takes the save area `kept` of this job's check that stepped aside,
    /// when the design is still in the same case (no file, or changes to
    /// the same file); a kept area of another job goes back to `slot`.
    fn take_kept(
        &mut self,
        kept: Option<(JobId, OfferState)>,
        slot: &mut Option<(JobId, OfferState)>,
    ) {
        match (kept, &self.offer) {
            (Some((job, offer)), Some(fresh)) if job == self.job && fresh.file == offer.file => {
                self.offer = Some(offer);
            }
            (Some((job, offer)), _) if job != self.job => *slot = Some((job, offer)),
            _ => {}
        }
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

    /// The check opened by itself at `at` (see
    /// [`StartCheck::opened_by_itself`]).
    pub fn opened_by_itself(mut self, at: std::time::Instant) -> Self {
        self.opened_by_itself = Some(at);
        self
    }

    /// How much of its quiet moment is left at `now`.
    pub fn quiet_left(&self, now: std::time::Instant) -> Option<std::time::Duration> {
        let at = self.opened_by_itself?;
        QUIET
            .checked_sub(now.saturating_duration_since(at))
            .filter(|d| !d.is_zero())
    }

    fn texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        if self.texture.is_none()
            && let Some(png) = self.drawing.take()
        {
            let p = tiny_skia::Pixmap::decode_png(&png).ok()?;
            let image = egui::ColorImage::from_rgba_premultiplied(
                [p.width() as usize, p.height() as usize],
                p.data(),
            );
            self.texture = Some(ctx.load_texture(
                format!("flatcraft-start-check-{}", self.job.0),
                image,
                egui::TextureOptions::LINEAR,
            ));
        }
        self.texture.clone()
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

/// The start checks of the window: the open one, and the ones the person
/// put off with "Not now".
#[derive(Debug, Default)]
pub struct StartChecks {
    pub open: Option<StartCheck>,
    /// Checks put off with "Not now": they do not open on their own again.
    dismissed: HashSet<Key>,
    /// The job whose check the person asked for (a message's button).
    asked: Option<JobId>,
    /// The job whose check stepped aside for another dialog: it comes
    /// back first once that dialog is closed.
    aside: Option<JobId>,
    /// The save area of a check that stepped aside (for another dialog or
    /// a simulation hold): its picks and its last failed save come back
    /// with it while the design is still in the same case.
    kept: Option<(JobId, OfferState)>,
    /// The runner's revision at the last look.
    scanned: Option<u64>,
    /// The jobs waiting at a start check, in the runner's order.
    waits: Vec<(JobId, Check)>,
}

impl StartChecks {
    /// Keeps the save area of `open`, which steps aside, for when it
    /// comes back.
    fn keep(&mut self, open: StartCheck) {
        if let Some(offer) = open.offer {
            self.kept = Some((open.job, offer));
        }
    }

    /// Opens the check of job `id` again (a message's button).
    pub fn ask(&mut self, id: JobId) {
        self.asked = Some(id);
    }
}

/// One line: a tick box with the line's name, then its value and a dimmed
/// line under it.
fn line(
    ui: &mut Ui,
    t: &Tokens,
    ticked: &mut bool,
    name: &str,
    value: &str,
    sub: Option<&str>,
    extra: impl FnOnce(&mut Ui),
) {
    ui.horizontal_top(|ui| {
        // The tick boxes in one column, at the top of their line.
        ui.allocate_ui_with_layout(
            egui::vec2(metrics::LABEL_MAX, metrics::CONTROL),
            egui::Layout::left_to_right(egui::Align::Min),
            |ui| {
                ui.set_min_width(metrics::LABEL_MAX);
                let r = ui.checkbox(ticked, name);
                set_name(ui, &r, name);
                card(&r, name, TICK_HINT, None, false);
            },
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            ui.add(egui::Label::new(RichText::new(value).color(t.text).strong()).wrap());
            if let Some(sub) = sub {
                ui.add(egui::Label::new(RichText::new(sub).color(t.text_dim)).wrap());
            }
            extra(ui);
        });
    });
}

/// Shows the open check and returns the answer of this frame: Primary
/// starts, Secondary stops the job, Cancel is "Not now". `now` is the
/// window's clock, for the quiet moment of a check that opened by itself.
/// `keyboard`: the person's "Reach the start button with the keyboard"
/// (Tab reaches the start button; see [`Dialog::keyboard_primary`]).
pub fn show(
    ctx: &egui::Context,
    open: &mut StartCheck,
    t: &Tokens,
    now: std::time::Instant,
    keyboard: bool,
) -> Option<Answer> {
    let quiet = open.quiet_left(now);
    if let Some(left) = quiet {
        ctx.request_repaint_after(left);
    }
    let c = open.check.clone();
    let head = open
        .colour
        .and_then(|i| t.step_colours.get(usize::from(i)).copied());
    let mut dialog = Dialog::new(DIALOG_ID, Kind::Warning, open.title())
        .title_marker(head)
        .about(open.job.0.wrapping_mul(1024) + c.step_index as u64)
        .primary(start_label(&c))
        .primary_hint(start_hint(&c))
        .primary_blocked(c.blocked.clone())
        .cancel(NOT_NOW)
        .cancel_hint(NOT_NOW_HINT)
        // Enter and Escape are "Not now"; the start button takes a click,
        // or Enter or Space once Tab reached it when the person asked so.
        .safe_default()
        .keyboard_primary(keyboard)
        .quiet(quiet.is_some())
        // The save area, the recall card and the lines may be taller than
        // the window: they scroll, the title and the buttons stay.
        .scrolls()
        .blocked_line(super::save_offer::NO_FOLDER_KNIFE, NO_FOLDER_LINE);
    if let Some(failed) = failure_line(&c) {
        dialog = dialog.body(failed);
    }
    dialog = dialog.body(lead(&c));
    if stops(&c) {
        dialog = dialog.secondary(STOP_JOB, false).secondary_hint(STOP_HINT);
    }
    let texture = open.texture(ctx);
    let ticked = &mut open.ticked;
    let offer = &mut open.offer;
    let changed = open.changed;
    let (job_saving, saver_busy) = (open.job_saving, open.saver_busy);
    let recalls = &open.recall;
    let use_why = open.use_why;
    let mut use_clicked = false;
    let answer = dialog.show_with(ctx, t, |ui| {
        // The room before the next block: SPACE_8, SPACE_12 after the line.
        let mut gap = metrics::SPACE_8;
        // What happens to the design first: above everything else, apart
        // from the check below by a hairline.
        let parted = if let Some(offer) = offer.as_mut() {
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
        if !c.hand_actions.is_empty() {
            space(ui);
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
        // What differs from the last good cut: only a hint.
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
            use_clicked = super::recall::show(ui, t, recalls, card, use_why);
        }
        if !c.machine_changes.is_empty() {
            space(ui);
            ui.label(RichText::new(MACHINE_CHANGES_HEADING).color(t.text_dim));
            ui.add(
                egui::Label::new(RichText::new(Change::line(&c.machine_changes)).color(t.text))
                    .wrap(),
            );
        }
        for line in &c.info {
            space(ui);
            ui.add(egui::Label::new(RichText::new(line).color(t.text_dim)).wrap());
        }
        space(ui);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_8;
            {
                let connected = plug_line(&c);
                let [machine, mat, material, tool] = ticked;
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
                    if let Some(tex) = &texture {
                        let image =
                            egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                                .max_size(egui::Vec2::splat(DRAWING))
                                .alt_text(DRAWING_NAME);
                        ui.add(image);
                    }
                });
                // The values and where they come from ("speed 5, force 10,
                // 1 pass, blade 1 (your setting)"); an export machine
                // shows none: the other app sets them.
                let values = c
                    .values
                    .strip_prefix(&format!("{}: ", c.material))
                    .map(str::to_string);
                // A mirrored cut says so, for material cut from the back.
                let numbers = match (values, flatcraft_engine::mirror::line(c.mirror)) {
                    (Some(v), Some(how)) => Some(format!("{v}. {how}")),
                    (v, how) => v.or_else(|| how.map(str::to_string)),
                };
                line(
                    ui,
                    t,
                    material,
                    "Material",
                    &c.material,
                    numbers.as_deref(),
                    |_| {},
                );
                match &c.tool {
                    ToolLine::Pen => line(ui, t, tool, "Pen", PEN_LINE, None, |_| {}),
                    ToolLine::Blade { setting } => {
                        let value = match setting {
                            Some(n) => format!("Set to {n}"),
                            None => BLADE_ANY.to_string(),
                        };
                        line(ui, t, tool, "Blade", &value, Some(BLADE_SUB), |_| {});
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
        let hold = save_hold(offer.as_ref(), job_saving, saver_busy);
        c.blocked.clone().or(hold.map(str::to_string))
    });
    // Too soon after it opened by itself: the click was meant for
    // something else, as for the start button.
    open.use_clicked = use_clicked && quiet.is_none() && use_why.is_none();
    answer
}

/// The start check `c` of job `id`, with the job's drawing, what it
/// offers about saving (`offer`, see [`OfferOf`]) and, between steps, the
/// colour of the step it is about (a run of the force ladder has the
/// colour of the step that holds the pattern).
fn check_of(runner: &JobRunner, id: JobId, c: Check, offer: OfferOf) -> StartCheck {
    let frozen = runner.frozen(id);
    let drawing = frozen.as_ref().map(|j| Arc::clone(&j.thumbnail));
    let colour = frozen
        .as_ref()
        .filter(|_| c.reason == CheckReason::NextStep)
        .and_then(|j| j.steps.get(c.step_index))
        .map(|s| s.step.colour.0);
    StartCheck::new(id, c, drawing)
        .with_colour(colour)
        .with_offer(offer)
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
    /// person's design (see [`OfferOf`]): nothing but at the check of the
    /// first step (a start, or after a failure). The area and the
    /// "changed after Send" note need "Offer to save"; a design saved
    /// meanwhile exactly as clicked is noted on the job with it on or off.
    /// Never call it while holding the session lock.
    pub fn job_offer_state(&self, id: JobId, c: &Check) -> OfferOf {
        let nothing = (None, false, None);
        let first = c.step_index == 0
            && matches!(c.reason, CheckReason::Start | CheckReason::AfterFailure(_));
        if !first {
            return nothing;
        }
        let (offer, on, last, doc_id) = {
            let s = super::lock(&self.session);
            // Lock order: the session, then the runner.
            let runner = Arc::clone(&s.jobs);
            let Some(job) = runner.frozen(id) else {
                return nothing;
            };
            let doc_id = job.at_click.map(|at| at.doc_id);
            let live = doc_id.and_then(|d| s.doc_index(d).ok()).map(|i| &s.docs[i]);
            let offer = job_offer(&job, runner.saved_path(id).as_deref(), live);
            (
                offer,
                s.prefs.offer_save,
                s.prefs.last_save_folder.clone(),
                doc_id,
            )
        };
        match offer {
            JobOffer::Adopt(path) => (None, false, Some(path)),
            _ if !on => nothing,
            JobOffer::NoFile => {
                let name = doc_id.map(|d| self.doc_name(d)).unwrap_or_default();
                let folder = last.filter(|f| f.is_dir());
                (Some(OfferState::no_file(name, folder)), false, None)
            }
            JobOffer::Changes(path) => {
                let day = today((self.wall_clock)(), &jiff::tz::TimeZone::system());
                (Some(OfferState::changes(path, day)), false, None)
            }
            JobOffer::Changed => (None, true, None),
            JobOffer::None => nothing,
        }
    }

    /// The start check `c` of job `id`, as [`check_of`] builds it, with
    /// what it offers about saving.
    fn build_check(&self, runner: &JobRunner, id: JobId, c: Check) -> StartCheck {
        let offer = self.job_offer_state(id, &c);
        let name = self.tab_name(runner, id, &c);
        self.with_recall(check_of(runner, id, c, offer).with_name(name))
    }

    /// The tab's name of the design of job `id` when the job has no file
    /// name of its own (the design had no file and nobody named the job),
    /// so the title names it as the tab and the save area do: "Untitled 1",
    /// "Untitled 1-selection" for Cut selected only. `None` while the job
    /// has its own name or the tab is closed. Never call it while holding
    /// the session lock.
    fn tab_name(&self, runner: &JobRunner, id: JobId, c: &Check) -> Option<String> {
        let job = runner.frozen(id)?;
        if job.path.is_some() {
            return None;
        }
        let rest = c.job.strip_prefix(flatcraft_engine::job::DEFAULT_NAME)?;
        if !(rest.is_empty() || rest == "-selection") {
            return None;
        }
        let doc = job.at_click?.doc_id;
        super::lock(&self.session).doc_index(doc).ok()?;
        Some(format!("{}{rest}", self.doc_name(doc)))
    }

    /// Fills `recall` of `check`: on a Start or AfterFailure check every
    /// step of the frozen job, on NextStep or Resume its own step, against
    /// the last good cut on the job's plotter. An HPGL job's steps compare
    /// no force, and speed only as the preset's `VS` (ruling X2). Never
    /// call it while holding the session lock.
    pub(crate) fn with_recall(&self, mut check: StartCheck) -> StartCheck {
        use flatcraft_device::Protocol;
        use flatcraft_engine::cutlog::CutLanguage;
        // The runner first, with the session lock released; the session
        // after, for the cut log and the blade names.
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        let Some(job) = runner.frozen(check.job) else {
            return check;
        };
        let (language, hpgl_speed) = match job.profile.protocol {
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
        let name = |id: &str| {
            s.materials
                .data
                .blade(id)
                .map_or_else(|| id.to_string(), |b| b.name.clone())
        };
        check.recall = flatcraft_engine::recall::recall(&log, &job.profile.id, &now, &name);
        check
    }

    /// Why "Use those" of the open check `open` is dimmed now (the first
    /// that applies): an agent's job, a one-off, a job between steps or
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

    /// Why the Cut panel's "Use those" for the document `doc_id` is dimmed
    /// now (the first that applies): a job of the document runs, pauses or
    /// waits between steps; a job of the document was frozen at its click
    /// and has not started (with the reason its own check gives, see
    /// [`Self::doc_job_holds`]); a blade differs; nothing to put back (only an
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
    /// `job` (the Cut panel), nothing is applied while a job of the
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
        // The Cut panel's click came from a frame drawn before: a job of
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
        self.ui.cut.machine_pick.insert(doc_id, machine);
        match self.queue_send(doc_id, &plotter_id) {
            Ok(new) => {
                if self
                    .ui
                    .start_check
                    .open
                    .as_ref()
                    .is_some_and(|o| o.job == job)
                {
                    self.ui.start_check.open = None;
                }
                self.sends.forget(job);
                runner.cancel(job);
                self.follow_send(ctx, new, doc_id, Some(material), false);
            }
            Err(e) => self.toast(Toast::error(super::person_text(&e))),
        }
    }

    /// Opens the start check of the first job that waits at one, keeps
    /// the open one current, and drops it when its job no longer waits.
    /// One dialog at a time: while another dialog is open, the open check
    /// steps aside (the job keeps waiting) and comes back after it, and no
    /// new check opens. A check whose save runs never steps aside: it
    /// stays while its job waits at it, so the job starts once the file is
    /// written. Never call it while holding the session lock.
    pub(crate) fn pump_start_checks(&mut self, ctx: &egui::Context) {
        let (runner, has_ui) = {
            let s = super::lock(&self.session);
            (Arc::clone(&s.jobs), s.has_ui)
        };
        if !has_ui {
            self.ui.start_check.open = None;
            return;
        }
        let revision = runner.revision();
        let sc = &mut self.ui.start_check;
        let mut rebuild = None;
        if sc.scanned != Some(revision) {
            sc.scanned = Some(revision);
            sc.waits = runner
                .jobs()
                .into_iter()
                .filter_map(|j| match j.state {
                    JobState::Waiting(c) if is_start_check(&c) => Some((j.id, c)),
                    _ => None,
                })
                .collect();
            let keys: HashSet<Key> = sc.waits.iter().map(|(id, c)| key(*id, c)).collect();
            sc.dismissed.retain(|k| keys.contains(k));
            // The open check follows its job: gone when it no longer
            // waits, new when it waits at another check. The same check
            // keeps what the person picked in its save area.
            if let Some(open) = &sc.open {
                match sc.waits.iter().find(|(id, _)| *id == open.job) {
                    Some((_, c)) if key(open.job, c) == key(open.job, &open.check) => {}
                    Some((id, c)) => rebuild = Some((*id, c.clone())),
                    None => sc.open = None,
                }
            }
            let waiting: HashSet<JobId> = sc.waits.iter().map(|(id, _)| *id).collect();
            self.ui.toasts.retain(|t| match &t.action {
                Some(ToastAction::StartCheck(id)) => waiting.contains(id),
                _ => true,
            });
        }
        if let Some((id, c)) = rebuild {
            let check = self.build_check(&runner, id, c);
            self.ui.start_check.open = Some(check.opened_by_itself((self.clock)()));
        }
        let saving = self
            .ui
            .start_check
            .open
            .as_ref()
            .is_some_and(StartCheck::saving);
        // A simulated job's next check waits until Simulate played the
        // step before (`pump_sim_jobs`): it steps aside meanwhile.
        if let Some(open) = &self.ui.start_check.open
            && !saving
            && self.sim_holds(open.job)
        {
            let open = self.ui.start_check.open.take().expect("open");
            self.ui.start_check.keep(open);
        }
        if super::other_modal_open(&self.ui) {
            let sc = &mut self.ui.start_check;
            if !saving && let Some(open) = sc.open.take() {
                sc.aside = Some(open.job);
                sc.keep(open);
            }
            return;
        }
        if self.ui.start_check.open.is_some() {
            return;
        }
        let held: HashSet<JobId> = self
            .ui
            .start_check
            .waits
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| self.sim_holds(*id))
            .collect();
        let sc = &mut self.ui.start_check;
        let asked = sc.asked.take().filter(|a| !held.contains(a));
        let aside = sc.aside.take();
        let next = asked
            .or(aside)
            .and_then(|a| sc.waits.iter().find(|(id, _)| *id == a))
            .filter(|(id, _)| !held.contains(id))
            .or_else(|| {
                sc.waits
                    .iter()
                    .find(|(id, c)| !held.contains(id) && !sc.dismissed.contains(&key(*id, c)))
            })
            .cloned();
        if let Some((id, c)) = next {
            sc.dismissed.remove(&key(id, &c));
            let kept = sc.kept.take();
            let mut check = self.build_check(&runner, id, c);
            check.take_kept(kept, &mut self.ui.start_check.kept);
            self.ui.start_check.open = Some(if asked.is_some_and(|a| a == id) {
                check
            } else {
                check.opened_by_itself((self.clock)())
            });
            self.ui
                .toasts
                .retain(|t| t.action != Some(ToastAction::StartCheck(id)));
            ctx.request_repaint();
        }
    }

    /// Shows the open start check and does what the person answered.
    pub(crate) fn start_check_dialog(&mut self, ctx: &egui::Context) {
        let t = self.tokens;
        let Some(job) = self.ui.start_check.open.as_ref().map(|o| o.job) else {
            return;
        };
        let now = (self.clock)();
        let keyboard = super::lock(&self.session).prefs.keyboard_start;
        let blocked = self.start_blocked(job);
        let runner: Arc<JobRunner> = Arc::clone(&super::lock(&self.session).jobs);
        // This job's save, from the press of Start (the saver) until the
        // engine's mark ends; another job's save holds only a save.
        let job_saving = runner.is_saving(job) || self.saver.saving_for(job);
        let saver_busy = self.saver.busy() && !self.saver.saving_for(job);
        let Some(open) = &mut self.ui.start_check.open else {
            return;
        };
        open.check.blocked = blocked;
        open.job_saving = job_saving && !open.saving();
        open.saver_busy = saver_busy && !open.saving();
        let use_why = self
            .ui
            .start_check
            .open
            .as_ref()
            .and_then(|o| self.use_why(o));
        let Some(open) = &mut self.ui.start_check.open else {
            return;
        };
        open.use_why = use_why;
        let answer = show(ctx, open, &t, now, keyboard);
        // "Use those": the values of the last good cut, then a new send.
        if std::mem::take(&mut open.use_clicked)
            && let Some(params) = use_params(&open.recall)
            && let Some(at) = runner.frozen(job).and_then(|f| f.at_click)
        {
            self.use_last_good(ctx, Some(job), at.doc_id, params);
            ctx.request_repaint();
            return;
        }
        let Some(open) = &mut self.ui.start_check.open else {
            return;
        };
        // "Pick a folder..." in the area: the picker opens after the frame
        // drew. Cancel keeps the folder there was.
        if let Some(offer) = open.offer.as_mut()
            && offer.take_pick()
        {
            let req = FileRequest {
                title: PICKER_TITLE.to_string(),
                directory: super::sends::start_dir(
                    offer.folder.as_deref(),
                    self.documents_dir.as_deref(),
                ),
                ..FileRequest::default()
            };
            if let Some(dir) = self.files.pick_folder(&req) {
                offer.folder = Some(dir);
            }
            ctx.request_repaint();
        }
        let Some(answer) = answer else {
            return;
        };
        let open = self.ui.start_check.open.take().expect("open");
        match answer {
            Answer::Primary => self.start_or_save(ctx, &runner, open, now),
            Answer::Secondary => runner.stop(open.job),
            Answer::Cancel => {
                self.ui
                    .start_check
                    .dismissed
                    .insert(key(open.job, &open.check));
                self.ui
                    .toasts
                    .retain(|t| t.action != Some(ToastAction::StartCheck(open.job)));
                self.toast(
                    Toast::info(waits(
                        open.name.as_deref().unwrap_or(&open.check.job),
                        &open.check.machine,
                    ))
                    .with_action(ToastAction::StartCheck(open.job)),
                );
            }
        }
        ctx.request_repaint();
    }

    /// The start button of `open`: saves the design first when the area
    /// says so (the check stays open meanwhile and the job starts once the
    /// file is written, see [`Self::pump_saves`]), else starts the job now.
    fn start_or_save(
        &mut self,
        ctx: &egui::Context,
        runner: &JobRunner,
        mut open: StartCheck,
        now: std::time::Instant,
    ) {
        // Checked before the target: a ticked box without a folder has no
        // target, and must never start without saving.
        if open.save_hold().is_some() {
            self.ui.start_check.open = Some(open);
            return;
        }
        let job = open.job;
        let c = open.check.clone();
        if let Some(target) = open.offer.as_ref().and_then(OfferState::target) {
            let after = After::Start {
                job,
                step_index: c.step_index,
                reason: c.reason.clone(),
            };
            let work = SaveWork::ForJob { job, target };
            let started = self.saver.start(ctx, &self.session, work, after);
            if let Some(offer) = open.offer.as_mut()
                && started
            {
                offer.saving = true;
                offer.error = None;
            }
            self.ui.start_check.open = Some(open);
            return;
        }
        // Saved meanwhile exactly as clicked: the job names that file.
        if let Some(path) = open.adopt.take()
            && let Err(e) = runner.note_saved(job, path, Origin::User)
        {
            // The job goes on with its frozen path; only the entry misses
            // the file.
            eprintln!(
                "warning: the saved file was not noted on job {}: {e}",
                job.0
            );
        }
        self.start_job(runner, job, c.step_index, &c.reason, now);
    }

    /// The person's start of job `job` at its check `step_index`, `reason`.
    fn start_job(
        &mut self,
        runner: &JobRunner,
        job: JobId,
        step_index: usize,
        reason: &CheckReason,
        now: std::time::Instant,
    ) {
        match runner.start_if(job, step_index, reason, Origin::User, false) {
            Ok(()) => {}
            // The job waits at another check than the one shown: show that
            // one, with its quiet moment.
            Err(CommandError::Refused(why)) if why == OTHER_CHECK => {
                if let Some(JobState::Waiting(c)) = runner.get(job).map(|j| j.state)
                    && is_start_check(&c)
                {
                    let check = self.build_check(runner, job, c);
                    self.ui.start_check.open = Some(check.opened_by_itself(now));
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
                step_index,
                reason,
            } => self.saved_for_start(job, step_index, &reason, saved),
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
                        doc_id,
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
        step_index: usize,
        reason: &CheckReason,
        saved: Saved,
    ) {
        let runner: Arc<JobRunner> = Arc::clone(&super::lock(&self.session).jobs);
        let now = (self.clock)();
        match saved {
            Ok((_, path)) => {
                // The "Saved" message, the recent list and the last folder.
                self.saved(&serde_json::json!({ "path": path }));
                let ours = self
                    .ui
                    .start_check
                    .open
                    .as_ref()
                    .is_some_and(|o| o.job == job && o.saving());
                if ours {
                    self.ui.start_check.open = None;
                    self.start_job(&runner, job, step_index, reason, now);
                } else if let Some(c) = self
                    .ui
                    .start_check
                    .open
                    .as_ref()
                    .filter(|o| o.job == job)
                    .map(|o| o.check.clone())
                {
                    // Opened again after "Not now" while the file was
                    // written: it offers what is left now (the file is
                    // noted on the job). The person starts it.
                    let offer = self.job_offer_state(job, &c);
                    if let Some(open) = &mut self.ui.start_check.open {
                        let (offer, changed, adopt) = offer;
                        open.offer = offer;
                        open.changed = changed;
                        open.adopt = adopt;
                    }
                }
                // Else "Not now", or the job ended: nothing starts, and the
                // job keeps the file noted.
            }
            Err(e) => {
                let open = self
                    .ui
                    .start_check
                    .open
                    .as_mut()
                    .filter(|o| o.job == job)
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
                    // No check to untick or pick in (Not now, or the job
                    // was stopped): only why.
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
    /// document `doc_id` now, with the Cut panel's reasons. Never call it
    /// while holding the session lock.
    pub(crate) fn doc_job_holds_now(&self, doc_id: u64) -> Option<&'static str> {
        let runner = Arc::clone(&super::lock(&self.session).jobs);
        self.doc_job_holds(&runner, doc_id)
    }

    /// Why the Cut panel's "Use those" must not change the document
    /// `doc_id` now: a job of it runs, is paused or waits between steps
    /// ([`super::recall::RUNNING_WHY`]); or a job of it was frozen at its
    /// click and has not started: in line, waiting for a folder, or at the
    /// check of its first step (a start or after a failure). For such a
    /// job the reason is the one its own check gives: an agent's job
    /// ([`super::recall::AGENT_JOB_WHY`]), a one-off
    /// ([`super::recall::ONE_OFF_WHY`]), else the person's own job: at its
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
                why = why.or(Some(r::AGENT_JOB_WHY));
            } else if !frozen.tests_alone.is_empty() || self.sends.one_off(j.id) {
                why = why.or(Some(r::ONE_OFF_WHY));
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
