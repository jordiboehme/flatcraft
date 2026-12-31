//! Short messages at the bottom left of the canvas in Layout and Prepare
//! (the bottom-right corner of the window elsewhere), stacked with the
//! newest at the bottom. Over the canvas they never cover a control of
//! the side panels, like Send or the rating of a cut. Each card has a coloured status dot, a title and an
//! optional detail line (a full path, wrapped, never cut), and a × at the
//! top right with a thin ring that shrinks over the toast's lifetime.
//!
//! Info and success toasts stay 5 s, warnings 8 s, errors until closed
//! (no ring). Hovering a toast pauses its clock, and so does sitting
//! behind Materials or a question of Machines, where it cannot be
//! clicked. A toast with a file (a saved project, a written job) shows that file in Finder or Explorer
//! when clicked. A toast that asks the person to do something (an
//! agent's job waits for a folder, the one-tap rating on the end note of
//! a USB job) has a button for it and stays until it is answered or
//! closed, at the bottom of the stack, below newer toasts. The thanks
//! note after a one-tap rating keeps its Change... and fades like a
//! success toast. The note after the X of a hint and that of a design taken
//! off the cut list keep their Undo and fade like a warning, and so does
//! the note of a design put on it, with its Open Jobs. A notice that must not be missed (shape changes a reload
//! reset) stays until closed, also once its Undo is gone. With reduced
//! motion the ring is not drawn;
//! the lifetime stays the same.

use crate::ui::metrics;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Color32, RichText};

use super::icons::{self, Icon};
use super::theme::Tokens;

/// How long an info or a success toast stays visible.
pub const LIFETIME: Duration = Duration::from_secs(5);
/// How long a warning stays visible.
pub const WARNING_LIFETIME: Duration = Duration::from_secs(8);

/// Width of a toast card.
pub const WIDTH: f32 = 340.0;
/// The hover card of a toast with a file.
pub const REVEAL_HINT: &str = "A click shows the file in your file manager.";
/// The accessible name of a toast's × button.
pub const CLOSE_NAME: &str = "Close message";
/// The button of a toast about a job that waits for a folder.
pub const PICK_FOLDER: &str = "Pick a folder";
/// The hover card of [`PICK_FOLDER`].
pub const PICK_FOLDER_CARD: &str = "Opens the folder picker and saves the job's file where you say. Cancel in the picker cancels the job.\nThe job goes on after that. A machine that remembers its folder keeps this one for next time.";

/// The button of a notice whose step can be taken back.
pub const UNDO: &str = "Undo";
/// The hover card of [`UNDO`].
pub const UNDO_RESET_CARD: &str = "Takes back this step, with the shape changes it reset.";
/// The hover card of [`UNDO`] on the notice of a step that reset line
/// styles.
pub const UNDO_LINE_RESET_CARD: &str = "Takes back this step, with the line styles it reset.";
/// The hover card of [`UNDO`] on the notice of a step that reset shape
/// changes and line styles.
pub const UNDO_BOTH_RESET_CARD: &str =
    "Takes back this step, with the shape changes and the line styles it reset.";
/// The hover card of [`UNDO`] on the notice of a material change.
pub const UNDO_MATERIAL_CARD: &str =
    "Takes back the material change, with the values you set by hand.";

/// The hover card of [`UNDO`] on the notice of a material put on a step in
/// Materials.
pub const UNDO_USED_CARD: &str = "Puts back the material the step had before.";

/// The hover card of [`UNDO`] on the notice of a job's settings that are
/// back on a design.
pub const UNDO_SETTINGS_CARD: &str = "Puts the settings back as they were before.";

/// The hover card of [`UNDO`] on the notice of a file preset for a design.
pub const UNDO_FILE_PRESET_CARD: &str = "Gives this design the preset back that it had before.";

/// The hover card of [`UNDO`] on the notice of a paste.
pub const UNDO_PASTE_CARD: &str = "Takes the pasted objects away again.";

/// The hover card of [`UNDO`] on the notice of Split by colour.
pub const UNDO_SPLIT_CARD: &str =
    "Puts the design back into one piece and takes the new steps away.";

/// The hover card of [`UNDO`] on the notice of projections that became
/// plain objects.
pub const UNDO_PLAIN_CARD: &str =
    "Takes back what you just did, so the copies follow their originals again.";

/// The hover card of [`UNDO`] on the notice of jobs removed from the
/// journal.
pub const RESTORE_CARD: &str =
    "Puts the removed jobs back into the journal and into Jobs, with their ratings.";

/// What the notice of several imported files asks, above [`OWN_PLACES`].
pub const OWN_PLACES_ASK: &str = "Do they belong on top of each other, like one file per colour? Put them back where the files have them.";

/// The button of that notice.
pub const OWN_PLACES: &str = "Use their own places";

/// [`OWN_PLACES_ASK`] when pages of a file came in.
pub const PAGE_PLACES_ASK: &str = "Do they belong on top of each other, like one page per colour? Put them back where the file has them.";

/// The hover card of [`OWN_PLACES`] when pages of a file came in.
pub const PAGE_PLACES_CARD: &str = "Takes back the arranging only, the pages stay imported.\nEach goes where its own page puts it, so layers of one design lie on each other again.";

/// [`OWN_PLACES_ASK`] when pages and whole files came in.
pub const MIXED_PLACES_ASK: &str = "Do they belong on top of each other, like one page or file per colour? Put them back where their files have them.";

/// The hover card of [`OWN_PLACES`] when pages and whole files came in.
pub const MIXED_PLACES_CARD: &str = "Takes back the arranging only, everything stays imported. Pictures have no place of their own and may pile up.\nEach goes where its own page or file puts it, so layers of one design lie on each other again.";

/// The hover card of [`OWN_PLACES`].
pub const OWN_PLACES_CARD: &str = "Takes back the arranging only, the files stay imported. Pictures have no place of their own and may pile up.\nEach goes where its own file puts it, so layers of one design lie on each other again.";

/// The button of a notice about a job: it shows the job in Jobs.
pub const SHOW_JOB: &str = "Show in Jobs";

/// The hover card of [`SHOW_JOB`].
pub const SHOW_JOB_CARD: &str = "Switches to Jobs and picks this job, so you see what it waits for and the button that goes on.";

/// The notice of a job that waits for the person at a start check while
/// they are outside Jobs. Its button is [`SHOW_JOB`].
pub fn waits_notice(job: &str, machine: &str) -> String {
    format!("{job} waits for you on {machine}.")
}

/// The card of the button that shows a saved file.
pub const SHOW_SAVED_CARD: &str = "Opens the folder of the saved file, with the file selected.";

/// The notice of a job that failed, with its reason.
pub fn failed_notice(job: &str, machine: &str, why: &str) -> String {
    format!("{job} failed on {machine}: {why}")
}

/// The notice of the person's send to a plotter that waits in line
/// behind another job of its machine. Its button is [`SHOW_JOB`].
pub fn up_next_notice(machine: &str) -> String {
    format!("Up next on {machine}.")
}

/// What an import of several brought in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Came {
    Files,
    /// Pages of files only.
    Pages,
    /// Pages and whole files.
    Both,
}

impl Came {
    /// The question above [`OWN_PLACES`].
    pub fn ask(self) -> &'static str {
        match self {
            Self::Files => OWN_PLACES_ASK,
            Self::Pages => PAGE_PLACES_ASK,
            Self::Both => MIXED_PLACES_ASK,
        }
    }

    /// The hover card of [`OWN_PLACES`].
    pub fn card(self) -> &'static str {
        match self {
            Self::Files => OWN_PLACES_CARD,
            Self::Pages => PAGE_PLACES_CARD,
            Self::Both => MIXED_PLACES_CARD,
        }
    }
}

/// What the button of a toast does.
#[derive(Debug, Clone, PartialEq)]
pub enum ToastAction {
    /// Opens the folder picker for this job, which waits for a folder.
    PickFolder(flatcraft_engine::jobs::JobId),
    /// Switches to Jobs and picks this job (its waiting step, if any), its
    /// start check card unfolded.
    ShowJob(flatcraft_engine::jobs::JobId),
    /// Takes back the last step of document `doc_id` (`edit.undo`), only
    /// while the document is still at `revision`: the window drops the
    /// button as soon as anything else changed. `card` is the button's
    /// hover card, which says what this step took.
    Undo {
        doc_id: u64,
        revision: u64,
        card: &'static str,
    },
    /// Takes back the arranging of several imported files (`edit.undo`), as
    /// [`ToastAction::Undo`] does its step. The question above the button
    /// goes with it: `after` is what the detail says then.
    OwnPlaces {
        doc_id: u64,
        revision: u64,
        after: Option<String>,
        /// The parameters of a colour split that was asked for while the
        /// button was there and has not landed yet.
        asked: Option<serde_json::Value>,
        /// Those of the one colour split that landed since. The button
        /// takes it back with the arranging and runs it again.
        split: Option<serde_json::Value>,
        /// What moves each object back, when the arranging is one undo step
        /// with the import (a window asked first): `(id, dx, dy)` in mm. Else
        /// it is a step of its own and this is empty.
        back: Vec<(u64, f64, f64)>,
        /// What came in.
        came: Came,
    },
    /// Gives machine `machine` its preset `preset` back
    /// ([`super::FlatCraftApp::use_preset`]), and takes back what that did to
    /// a design. A
    /// `copy` that was made for the machine goes again while nothing of it
    /// changed. `card` is the button's hover card, which names the preset.
    PresetBack {
        machine: flatcraft_engine::machines::MachineId,
        preset: String,
        design: Option<Box<super::machines::designs::DesignChange>>,
        copy: Option<CopyMade>,
        /// The blade that was in the machine the design went to.
        blade: Option<flatcraft_engine::in_use::BladeIn>,
        /// The name of `preset`, also once it is deleted.
        name: String,
        card: String,
    },
    /// Puts a removed tool back on the list of `machine`
    /// ([`super::FlatCraftApp::put_tool_back`]).
    ToolBack {
        machine: flatcraft_engine::machines::MachineId,
        was: Box<flatcraft_engine::machine_tools::RemovedTool>,
        card: String,
    },
    /// Undoes an answer to "Which blade is in your ...?"
    /// ([`super::FlatCraftApp::take_blade_back`]). [`Self::ChangeBlade`] stands
    /// beside it.
    BladeBack {
        machine: flatcraft_engine::machines::MachineId,
        set: Box<flatcraft_engine::machine_tools::BladeSet>,
    },
    /// Opens the blade `tool` of `machine` to type another offset. Never the
    /// action of a toast itself, only the second button ([`Self::beside`]).
    ChangeBlade {
        machine: flatcraft_engine::machines::MachineId,
        tool: String,
    },
    /// Opens the blade that is in `machine` in Machines, from the notice of
    /// the file that closed that question
    /// ([`super::FlatCraftApp::pick_blade_of`]).
    PickBlade {
        machine: flatcraft_engine::machines::MachineId,
    },
    /// The Undo of the note after that question was put away: asks about
    /// `machine` again. Keeps a lifetime.
    AskBlade {
        machine: flatcraft_engine::machines::MachineId,
    },
    /// Puts the values `before` of an own preset back while it is still
    /// `after` ([`super::FlatCraftApp::change_preset_of`]).
    ValuesBack {
        before: Box<flatcraft_device::PlotterProfile>,
        after: Box<flatcraft_device::PlotterProfile>,
        card: String,
    },
    /// Puts the cut log entries `ids` back into the journal, removed a
    /// moment ago in the Journal. Only while the Journal shows: another
    /// workspace drops the toast.
    RestoreEntries { ids: Vec<String> },
    /// Rate the cut `entry`: `step: Some(i)` draws Too shallow, Worked,
    /// Too deep and More... for its one blade step; `None` draws Rate...
    /// (several blade steps or a force ladder).
    Rate { entry: String, step: Option<u32> },
    /// The Undo of the note after a tip's X: shows the tip `id` again.
    /// Like Change..., it keeps a lifetime.
    ShowTip { id: &'static str },
    /// The Undo of the note after the X of a hint about the design: shows
    /// that hint again in document `doc_id`, whatever happened since.
    /// Keeps a lifetime too.
    ShowHint {
        doc_id: u64,
        hint: super::inspector::hide::HintRef,
    },
    /// Puts the design `id` back on the cut list
    /// ([`super::FlatCraftApp::undo_remove`]). Keeps a lifetime too, unless
    /// the toast says that an earlier Undo failed.
    UndoRemove {
        id: flatcraft_engine::cut_list::EntryId,
    },
    /// Goes to Jobs and shows the cut list, from the note about a design
    /// that was put on it. Keeps a lifetime too.
    OpenJobs,
    /// Shows `file` in the file manager; the toast stays. `card` is the
    /// button's hover card.
    ShowFile { file: PathBuf, card: String },
    /// The thanks note's "Change...": opens How did it go? for `entry`
    /// with the answer in it. The one action that keeps the toast's
    /// success lifetime (it fades as before).
    ChangeRating { entry: String },
}

/// A copy of a preset made for a machine: its id, and all of it as
/// it was stored.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyMade {
    pub id: String,
    pub stored: Box<flatcraft_device::PlotterProfile>,
    /// The changes of a page that were saved in it, for its Undo.
    pub typed: Option<Box<super::profiles_window::Typed>>,
}

/// What a one-tap rating button picked.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RatePick {
    Result(flatcraft_materials::record::CutResult),
    /// More...: the question, for what the buttons do not say.
    More,
}

impl ToastAction {
    /// The button's text.
    pub fn label(&self) -> &'static str {
        match self {
            Self::PickFolder(_) => PICK_FOLDER,
            Self::ShowJob(_) => SHOW_JOB,
            Self::ShowFile { .. } => super::files::show_in_label(),
            Self::OwnPlaces { .. } => OWN_PLACES,
            Self::Undo { .. }
            | Self::PresetBack { .. }
            | Self::ValuesBack { .. }
            | Self::ToolBack { .. }
            | Self::BladeBack { .. }
            | Self::AskBlade { .. }
            | Self::RestoreEntries { .. }
            | Self::ShowTip { .. }
            | Self::ShowHint { .. }
            | Self::UndoRemove { .. } => UNDO,
            Self::ChangeBlade { .. } => super::blade_question::CHANGE,
            Self::PickBlade { .. } => super::blade_question::SET_BLADE,
            Self::OpenJobs => super::put_on_list::OPEN_JOBS,
            Self::Rate { .. } => super::outcome::RATE_TAP,
            Self::ChangeRating { .. } => super::outcome::CHANGE_TAP,
        }
    }

    /// What a second button beside this one does, if there is one.
    pub fn beside(&self) -> Option<Self> {
        match self {
            Self::BladeBack { machine, set } => Some(Self::ChangeBlade {
                machine: machine.clone(),
                tool: set.blade_id().to_string(),
            }),
            _ => None,
        }
    }

    /// The button's hover card.
    pub fn card(&self) -> &str {
        match self {
            Self::PickFolder(_) => PICK_FOLDER_CARD,
            Self::ShowJob(_) => SHOW_JOB_CARD,
            Self::Undo { card, .. } => card,
            Self::OwnPlaces { came, .. } => came.card(),
            Self::ShowFile { card, .. } => card,
            Self::PresetBack { card, .. }
            | Self::ValuesBack { card, .. }
            | Self::ToolBack { card, .. } => card,
            Self::BladeBack { .. } => super::blade_question::BACK_CARD,
            Self::ChangeBlade { .. } => super::blade_question::CHANGE_CARD,
            Self::PickBlade { .. } => super::blade_question::SET_BLADE_CARD,
            Self::AskBlade { .. } => super::blade_question::ASK_AGAIN_CARD,
            Self::RestoreEntries { .. } => RESTORE_CARD,
            Self::ShowTip { .. } | Self::ShowHint { .. } => super::inspector::hide::UNDO_HIDE_CARD,
            Self::UndoRemove { .. } => super::jobs::cut_list::UNDO_CARD,
            Self::OpenJobs => super::put_on_list::OPEN_JOBS_CARD,
            Self::Rate { .. } => super::outcome::RATE_TAP_CARD,
            Self::ChangeRating { .. } => super::outcome::CHANGE_TAP_CARD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastKind {
    fn color(self, t: &Tokens) -> Color32 {
        match self {
            ToastKind::Info => t.accent_layout,
            ToastKind::Success => t.ok,
            ToastKind::Warning => t.warn,
            ToastKind::Error => t.danger,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Toast {
    /// Stable for the toast's life: its widgets keep their ids when a
    /// toast above it goes away.
    pub id: u64,
    /// The title.
    pub text: String,
    /// The line under the title, if any (a full path, say).
    pub detail: Option<String>,
    pub kind: ToastKind,
    /// When it was shown, by the window clock: set by
    /// `FlatCraftApp::toast`, `None` until then (it has not aged yet).
    pub created: Option<Instant>,
    /// A file a click on the toast shows in the file manager.
    pub reveal: Option<PathBuf>,
    /// The button under the text, if any. Such a toast stays until it
    /// is answered or closed.
    pub action: Option<ToastAction>,
    /// It stays until closed, also when its button is gone.
    pub sticky: bool,
    /// How long the pointer rested on it before, which does not count.
    pub paused: Duration,
    /// The pointer rests on it since then.
    pub hovered_since: Option<Instant>,
    /// It sits behind Materials or a question of Machines since then, where it
    /// cannot be clicked: its clock stands.
    pub behind_since: Option<Instant>,
}

impl Toast {
    pub fn info(text: impl Into<String>) -> Self {
        Self::new(text, ToastKind::Info)
    }

    pub fn success(text: impl Into<String>) -> Self {
        Self::new(text, ToastKind::Success)
    }

    pub fn warning(text: impl Into<String>) -> Self {
        Self::new(text, ToastKind::Warning)
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self::new(text, ToastKind::Error)
    }

    fn new(text: impl Into<String>, kind: ToastKind) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            text: text.into(),
            detail: None,
            kind,
            created: None,
            reveal: None,
            action: None,
            sticky: false,
            paused: Duration::ZERO,
            hovered_since: None,
            behind_since: None,
        }
    }

    /// Adds the line under the title.
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    /// A click on the toast shows `file` in the file manager.
    pub fn with_reveal(mut self, file: PathBuf) -> Self {
        self.reveal = Some(file);
        self
    }

    /// A button under the text does `action`.
    pub fn with_action(mut self, action: ToastAction) -> Self {
        self.action = Some(action);
        self
    }

    /// It stays until closed (see [`Toast::sticky`]).
    pub fn sticky(mut self) -> Self {
        self.sticky = true;
        self
    }

    /// How long it stays; `None` for an error, a sticky toast or a toast
    /// with a button, which stay until closed (or answered). Change... on
    /// a thanks note is the one button that keeps the lifetime.
    pub fn lifetime(&self) -> Option<Duration> {
        // The note after an X asks nothing; it stays as long as a warning,
        // to leave time for its Undo.
        // So do the notes of a design put on the cut list or taken off.
        if matches!(
            self.action,
            Some(
                ToastAction::ShowTip { .. }
                    | ToastAction::AskBlade { .. }
                    | ToastAction::ShowHint { .. }
                    | ToastAction::UndoRemove { .. }
                    | ToastAction::OpenJobs
            )
        ) && self.kind != ToastKind::Error
        {
            return Some(WARNING_LIFETIME);
        }
        let asks = self
            .action
            .as_ref()
            .is_some_and(|a| !matches!(a, ToastAction::ChangeRating { .. }));
        if asks || self.sticky {
            return None;
        }
        match self.kind {
            ToastKind::Info | ToastKind::Success => Some(LIFETIME),
            ToastKind::Warning => Some(WARNING_LIFETIME),
            ToastKind::Error => None,
        }
    }

    /// How long it has been shown at `now`, without the time the pointer
    /// rested on it or it sat behind a dialog.
    pub fn age(&self, now: Instant) -> Duration {
        let since =
            |at: Option<Instant>| at.map_or(Duration::ZERO, |h| now.saturating_duration_since(h));
        let resting = since(self.hovered_since) + since(self.behind_since);
        self.created
            .map_or(Duration::ZERO, |c| now.saturating_duration_since(c))
            .saturating_sub(self.paused + resting)
    }

    /// Its clock starts again at `now`, with no time from before: the
    /// pointer's earlier rest does not count either.
    pub fn restart(&mut self, now: Instant) {
        self.created = Some(now);
        self.paused = Duration::ZERO;
        self.hovered_since = None;
        self.behind_since = self.behind_since.map(|_| now);
    }

    /// Time left at `now`; `None` for a toast that stays.
    pub fn left(&self, now: Instant) -> Option<Duration> {
        self.lifetime().map(|l| l.saturating_sub(self.age(now)))
    }

    pub fn expired(&self, now: Instant) -> bool {
        self.left(now).is_some_and(|l| l.is_zero())
    }

    /// The pointer rests on it from `now` (`true`) or left it.
    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        match (hovered, self.hovered_since) {
            (true, None) => self.hovered_since = Some(now),
            (false, Some(since)) => {
                self.paused += now.saturating_duration_since(since);
                self.hovered_since = None;
            }
            _ => {}
        }
    }

    /// It sits behind Materials or a question of Machines from `now` (`true`),
    /// or not any more: its clock stands meanwhile, as while hovered.
    pub fn set_behind(&mut self, behind: bool, now: Instant) {
        match (behind, self.behind_since) {
            (true, None) => self.behind_since = Some(now),
            (false, Some(since)) => {
                self.paused += now.saturating_duration_since(since);
                self.behind_since = None;
            }
            _ => {}
        }
    }

    /// Its clock runs now: it has a lifetime, the pointer is elsewhere and
    /// no dialog hides it.
    pub fn running(&self) -> bool {
        self.lifetime().is_some() && self.hovered_since.is_none() && self.behind_since.is_none()
    }
}

/// Removes the expired toasts and returns how long until the next one
/// expires, if any has a running clock.
pub fn prune(toasts: &mut Vec<Toast>, now: Instant) -> Option<Duration> {
    toasts.retain(|t| !t.expired(now));
    toasts
        .iter()
        .filter(|t| t.running())
        .filter_map(|t| t.left(now))
        .min()
}

/// What the person did with the toasts this frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Show this file in the file manager.
    Reveal(PathBuf),
    /// Close the toast with this id.
    Close(u64),
    /// The button of the toast with this id was clicked. Rate... of a
    /// rating note comes as `Action(id, ToastAction::Rate { step: None, .. })`.
    Action(u64, ToastAction),
    /// A one-tap button of the rating note `toast` about step `step` of
    /// the cut `entry`.
    Rate {
        toast: u64,
        entry: String,
        step: u32,
        pick: RatePick,
    },
    /// Change... of the thanks note `toast`.
    ChangeRating { toast: u64, entry: String },
}

/// Where the notices go: the canvas, and what already sits on it that
/// they must leave free: the import report card (`report`, top right),
/// the status pills (`pills`, bottom left), the keep pick bar (`bar`,
/// bottom right), the banner of the object inside (`banner`, top
/// centre) and the open Debug window (`debug`, anywhere).
#[derive(Debug, Clone, Copy)]
pub struct Place {
    pub canvas: egui::Rect,
    pub report: Option<egui::Rect>,
    pub pills: Option<egui::Rect>,
    pub bar: Option<egui::Rect>,
    /// The banner of the object inside, top centre.
    pub banner: Option<egui::Rect>,
    /// The open Debug window. It starts at the bottom left, over the
    /// stack's corner; the stack goes above it while there is room.
    pub debug: Option<egui::Rect>,
}

impl Place {
    /// Over `canvas`, with nothing on it to leave free.
    pub fn over(canvas: egui::Rect) -> Self {
        Self {
            canvas,
            report: None,
            pills: None,
            bar: None,
            banner: None,
            debug: None,
        }
    }
}

/// The smallest height the stack needs for one notice. With less room
/// over the canvas the notices fold into one line ([`folded_label`]).
pub const MIN_STACK_HEIGHT: f32 = 48.0;
/// The narrowest a card gets on a narrow canvas.
pub const MIN_WIDTH: f32 = 160.0;

/// The one-line button the notices fold into on a canvas too short for a
/// card: "1 notice", "3 notices". A click opens them.
pub fn folded_label(n: usize) -> String {
    if n == 1 {
        "1 notice".to_string()
    } else {
        format!("{n} notices")
    }
}

/// The card of the folded line.
pub const FOLDED_HINT: &str = "The canvas is too short to show the notices here. A click opens them over the canvas, Hide folds them again.";
/// The button that folds opened notices again.
pub const FOLD_LABEL: &str = "Hide notices";
/// The card of [`FOLD_LABEL`].
pub const FOLD_HINT: &str = "Folds the notices back into one line, so the canvas is free again.";

/// The layer the notice stack is drawn on.
pub fn layer() -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("flatcraft-toasts"),
    )
}

fn behind_id() -> egui::Id {
    egui::Id::unique("flatcraft-toasts-behind")
}

/// Whether a dialog the window knows of stands over the notices this frame.
pub fn set_behind_dialog(ctx: &egui::Context, behind: bool) {
    ctx.data_mut(|d| d.insert_temp(behind_id(), behind));
}

fn rect_id() -> egui::Id {
    egui::Id::unique("flatcraft-toasts-rect")
}

fn open_id() -> egui::Id {
    egui::Id::unique("flatcraft-toasts-open")
}

/// Where the notice stack stood last frame over the canvas, if it shows
/// there: the Prepare canvas moves its zoom hint above it.
pub fn stack_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp(rect_id()))
}

/// Draws the toasts, oldest at the top, and tracks which one the pointer
/// rests on: at the bottom left of the canvas of `place` (above the
/// status pills) when there is one, else in the window's bottom-right
/// corner. Designs mostly sit at the top left of the mat, so the bottom
/// left covers the least. Over a canvas the stack never reaches past it,
/// onto the keep pick bar, the import report card or the banner of the
/// object inside, and it stands above the open Debug window when a card
/// fits there: a taller stack
/// scrolls, with the newest notice in view. `reduce_motion` leaves out
/// the rings. In the corner, `right_free` points at the window's right
/// edge stay free (the Machines rail on Home). Returns what was clicked.
pub fn show(
    ctx: &egui::Context,
    toasts: &mut [Toast],
    t: &Tokens,
    now: Instant,
    reduce_motion: bool,
    place: Option<Place>,
    right_free: f32,
) -> Vec<Event> {
    let mut events = Vec::new();
    if toasts.is_empty() {
        ctx.data_mut(|d| {
            d.remove::<egui::Rect>(rect_id());
            d.remove::<bool>(open_id());
        });
        return events;
    }
    let gap = metrics::SPACE_16;
    let mut width = WIDTH;
    // Folded into one line: the canvas is too short for a card.
    let mut folded = false;
    // Less room than one card needs between what sits on the canvas.
    let mut cramped = false;
    let opened: bool = ctx.data(|d| d.get_temp(open_id())).unwrap_or(false);
    let area = egui::Area::new(layer().id);
    let (area, max_height) = match place.filter(|p| p.canvas.is_positive()) {
        Some(p) => {
            let r = p.canvas;
            let left = r.left() + super::canvas::RULER + gap;
            // Never wider than the canvas: the side panels stay free.
            width = WIDTH.min(r.right() - gap - left).max(MIN_WIDTH);
            let right = left + width;
            let across = |o: &egui::Rect| o.right() > left && o.left() < right;
            let mut bottom = r.bottom() - gap;
            for o in [p.pills.filter(|o| o.height() >= 1.0), p.bar]
                .into_iter()
                .flatten()
                .filter(across)
            {
                bottom = bottom.min(o.top() - metrics::SPACE_8);
            }
            // Below the import report card and the banner of the object
            // inside, where they are over the stack's column.
            let top = [p.report, p.banner]
                .into_iter()
                .flatten()
                .filter(across)
                .map(|o| o.bottom() + metrics::SPACE_8)
                .fold(r.top() + super::canvas::RULER + gap, f32::max);
            // Above the Debug window, so its Job list and table stay free,
            // when a card fits there.
            if let Some(d) = p.debug.filter(across)
                && d.bottom() > top
                && d.top() < bottom
            {
                let above = d.top() - metrics::SPACE_8;
                if above - top >= MIN_STACK_HEIGHT {
                    bottom = above;
                }
            }
            let room = bottom - top;
            cramped = room < MIN_STACK_HEIGHT;
            folded = cramped && !opened;
            if cramped && opened {
                // Opened over the canvas on purpose: from its bottom up to
                // its top (over the ruler if need be), the Hide button
                // included, never past the top.
                let bottom = r.bottom() - gap;
                let button = ctx.global_style().spacing.interact_size.y + metrics::SPACE_8;
                // Never onto the banner of the object inside.
                let roof = p.banner.filter(across).map_or(r.top(), |b| b.bottom());
                let full = bottom - (roof + metrics::SPACE_8) - button;
                (
                    area.pivot(egui::Align2::LEFT_BOTTOM)
                        .fixed_pos(egui::pos2(left, bottom)),
                    full.max(1.0),
                )
            } else {
                (
                    area.pivot(egui::Align2::LEFT_BOTTOM)
                        .fixed_pos(egui::pos2(left, bottom)),
                    room.max(1.0),
                )
            }
        }
        None => (
            area.anchor(
                egui::Align2::RIGHT_BOTTOM,
                egui::vec2(-gap - right_free, -gap),
            ),
            f32::INFINITY,
        ),
    };
    let screen = ctx.content_rect().height();
    // Under a dialog (one the window opened, or a modal layer above the
    // stack) the notices take no keys: egui presses a focused button on
    // Enter or Space without asking whether a dialog is above it. Disabled,
    // they give up the keyboard; the dialog's backdrop dims them anyway.
    let behind = ctx
        .data(|d| d.get_temp::<bool>(behind_id()))
        .unwrap_or(false)
        || !ctx.memory(|m| m.is_above_modal_layer(layer()));
    let area = area.order(egui::Order::Foreground).show(ctx, |ui| {
        if behind {
            ui.disable();
        }
        // An area lays out in the size it had last frame: without room
        // to grow, a stack that got a toast would keep its old height and
        // scroll for good. The scroll area below caps the height.
        ui.set_max_height(screen);
        if folded {
            let label = folded_label(toasts.len());
            let b = ui.button(&label);
            super::groups::card(&b, &label, FOLDED_HINT, None, false);
            if b.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(open_id(), true));
            }
            return;
        }
        if opened && cramped {
            let b = ui.button(FOLD_LABEL);
            super::groups::card(&b, FOLD_LABEL, FOLD_HINT, None, false);
            if b.clicked() {
                ui.ctx().data_mut(|d| d.insert_temp(open_id(), false));
            }
        }
        egui::ScrollArea::vertical()
            .max_height(max_height)
            // A very short canvas still keeps the stack inside it (egui
            // keeps 64 pt by default).
            .min_scrolled_height(max_height.min(64.0))
            .stick_to_bottom(true)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = metrics::SPACE_8;
                // A toast with a button stays at the bottom, in view, below
                // newer toasts without one.
                let (plain, asking): (Vec<_>, Vec<_>) =
                    toasts.iter_mut().partition(|t| t.action.is_none());
                for toast in plain.into_iter().chain(asking) {
                    let (event, hovered) = card(ui, toast, t, now, reduce_motion, width);
                    toast.set_hovered(hovered, now);
                    events.extend(event);
                }
            });
    });
    ctx.data_mut(|d| {
        if place.is_some_and(|p| p.canvas.is_positive()) {
            d.insert_temp(rect_id(), area.response.rect);
        } else {
            d.remove::<egui::Rect>(rect_id());
        }
    });
    // egui places an area by last frame's size, and the stack is pinned at
    // its bottom (left over the canvas, right in the window corner): when
    // the size changed (a toast came or went), the cards stood in the
    // wrong place this pass. Draw again at once, so no click lands on a
    // card that only looked like it was there.
    let size_id = egui::Id::unique("flatcraft-toasts-size");
    let size = area.response.rect.size();
    let last: Option<egui::Vec2> = ctx.data(|d| d.get_temp(size_id));
    ctx.data_mut(|d| d.insert_temp(size_id, size));
    if last.is_some_and(|l| l != size) {
        ctx.request_discard("the toast stack changed size");
    }
    events
}

/// The layout of a card's detail line, `width` points wide: it wraps
/// between words, and a word longer than a row (a long path) breaks
/// where it must, so it is still shown whole.
fn detail_job(detail: &str, color: Color32, width: f32) -> egui::text::LayoutJob {
    egui::text::LayoutJob::simple(detail.to_string(), metrics::secondary(), color, width)
}

/// One toast card. Returns its event and whether the pointer is on it.
fn card(
    ui: &mut egui::Ui,
    toast: &Toast,
    t: &Tokens,
    now: Instant,
    reduce_motion: bool,
    width: f32,
) -> (Option<Event>, bool) {
    const X: f32 = 20.0;
    let pad = metrics::CARD_PAD;
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(t.ribbon_radius)
        .inner_margin(egui::Margin::same(pad as i8))
        .shadow(egui::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: Color32::from_black_alpha(40),
        });
    // The whole card is the click target of a toast with a file; it is
    // laid out first, so the × on top of it wins its own clicks.
    let bg = ui.painter().add(egui::Shape::Noop);
    let mut clicked = None;
    // Where its button starts.
    let mut below = f32::INFINITY;
    let inner = frame.show(ui, |ui| {
        ui.set_width(width - 2.0 * pad);
        ui.horizontal_top(|ui| {
            let line = metrics::line_height(ui, &metrics::heading());
            let (dot, _) =
                ui.allocate_exact_size(egui::vec2(metrics::DOT_SLOT, line), egui::Sense::hover());
            ui.painter()
                .circle_filled(dot.center(), 4.0, toast.kind.color(t));
            ui.vertical(|ui| {
                ui.set_max_width(
                    width - 2.0 * pad - metrics::DOT_SLOT - X - 2.0 * ui.spacing().item_spacing.x,
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(&toast.text)
                            .font(metrics::heading())
                            .color(t.text),
                    )
                    .wrap(),
                );
                if let Some(detail) = &toast.detail {
                    let job = detail_job(detail, t.text_dim, ui.available_width());
                    ui.add(egui::Label::new(job));
                }
                // A rating note asks while it has its buttons; the thanks
                // and a note that lost them ask no more.
                if matches!(toast.action, Some(ToastAction::Rate { .. })) {
                    let job = detail_job(super::outcome::TITLE, t.text_dim, ui.available_width());
                    ui.add(egui::Label::new(job));
                }
                match &toast.action {
                    // The one-tap row goes under the text, below.
                    Some(ToastAction::Rate { step: Some(_), .. }) => {}
                    Some(ToastAction::ChangeRating { entry }) => {
                        let label = super::outcome::CHANGE_TAP;
                        let b = ui.button(label);
                        super::groups::card(
                            &b,
                            label,
                            super::outcome::CHANGE_TAP_CARD,
                            None,
                            false,
                        );
                        if b.clicked() {
                            clicked = Some(Event::ChangeRating {
                                toast: toast.id,
                                entry: entry.clone(),
                            });
                        }
                    }
                    Some(action) => {
                        let mut button = |ui: &mut egui::Ui, action: &ToastAction| {
                            let b = ui.button(action.label());
                            super::groups::card(&b, action.label(), action.card(), None, false);
                            below = below.min(b.rect.top() - metrics::SPACE_4);
                            if b.clicked() {
                                clicked = Some(Event::Action(toast.id, action.clone()));
                            }
                        };
                        match action.beside() {
                            Some(second) => {
                                ui.horizontal(|ui| {
                                    button(ui, action);
                                    button(ui, &second);
                                });
                            }
                            None => button(ui, action),
                        }
                    }
                    None => {}
                }
            });
        });
        // The one-tap rating under the text, in the text column like every
        // other toast button but to the card's right edge: its four
        // buttons fit one row.
        if let Some(ToastAction::Rate {
            entry,
            step: Some(step),
        }) = &toast.action
        {
            ui.horizontal_top(|ui| {
                ui.allocate_exact_size(egui::vec2(metrics::DOT_SLOT, 0.0), egui::Sense::hover());
                ui.vertical(|ui| clicked = one_tap(ui, toast.id, entry, *step));
            });
        }
    });
    let rect = inner.response.rect;
    let id = egui::Id::unique(("flatcraft-toast", toast.id));
    // Only a toast with a file is clicked as a whole, down to its button;
    // any other body leaves the clicks to its button.
    let sense = if toast.reveal.is_some() {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let body = ui.interact(rect.with_max_y(rect.bottom().min(below)), id, sense);
    let mut event = clicked;
    if let Some(file) = &toast.reveal {
        let label = super::files::reveal_label();
        body.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, label));
        let body = body.clone().on_hover_cursor(egui::CursorIcon::PointingHand);
        super::groups::card(&body, label, REVEAL_HINT, None, false);
        if body.clicked() {
            event = Some(Event::Reveal(file.clone()));
        }
    }
    if body.hovered() {
        ui.painter().set(
            bg,
            egui::Shape::rect_filled(rect, t.ribbon_radius, t.surface.gamma_multiply(0.4)),
        );
    }
    // The × with its countdown ring.
    let x_rect = egui::Rect::from_center_size(
        egui::pos2(
            rect.right() - pad - X / 2.0 + 2.0,
            rect.top() + pad + X / 2.0 - 1.0,
        ),
        egui::Vec2::splat(X),
    );
    let x = ui.interact(x_rect, id.with("close"), egui::Sense::click());
    x.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, CLOSE_NAME));
    let x = x.on_hover_text(CLOSE_NAME);
    if x.hovered() {
        ui.painter()
            .circle_filled(x_rect.center(), X / 2.0, t.surface);
    }
    let tex = icons::texture_colored(ui.ctx(), Icon::Close, metrics::ICON_SMALL, t.text_dim);
    egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(metrics::ICON_SMALL),
    ))
    .paint_at(
        ui,
        egui::Rect::from_center_size(x_rect.center(), egui::Vec2::splat(metrics::ICON_SMALL)),
    );
    if let (Some(life), Some(left)) = (toast.lifetime(), toast.left(now))
        && !reduce_motion
    {
        let fraction = left.as_secs_f32() / life.as_secs_f32();
        ring(
            ui,
            x_rect.center(),
            X / 2.0 - 1.0,
            fraction,
            toast.kind.color(t),
        );
    }
    if x.clicked() {
        event = Some(Event::Close(toast.id));
    }
    let hovered = body.hovered() || x.hovered() || ui.rect_contains_pointer(rect);
    (event, hovered)
}

/// The one-tap rating of one blade step: Too shallow, Worked, Too deep
/// and More..., in one row that wraps. Each takes Tab and has its card.
fn one_tap(ui: &mut egui::Ui, toast: u64, entry: &str, step: u32) -> Option<Event> {
    use super::outcome as o;
    use flatcraft_materials::record::CutResult;
    let buttons = [
        (
            o::TOO_SHALLOW,
            o::TOO_SHALLOW_CARD,
            RatePick::Result(CutResult::TooShallow),
        ),
        (
            o::WORKED,
            o::WORKED_CARD,
            RatePick::Result(CutResult::Worked),
        ),
        (
            o::TOO_DEEP,
            o::TOO_DEEP_CARD,
            RatePick::Result(CutResult::TooDeep),
        ),
        (o::MORE_TAP, o::MORE_TAP_CARD, RatePick::More),
    ];
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        for (label, card, pick) in buttons {
            let b = ui.button(label);
            super::groups::card(&b, label, card, None, false);
            if b.clicked() {
                picked = Some(Event::Rate {
                    toast,
                    entry: entry.to_string(),
                    step,
                    pick,
                });
            }
        }
    });
    picked
}

/// The part of a ring that is left: from the top, clockwise.
fn ring(ui: &egui::Ui, center: egui::Pos2, radius: f32, fraction: f32, color: Color32) {
    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.0 {
        return;
    }
    let steps = (48.0 * fraction).ceil().max(2.0) as usize;
    let sweep = std::f32::consts::TAU * fraction;
    let points: Vec<egui::Pos2> = (0..=steps)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + sweep * i as f32 / steps as f32;
            center + radius * egui::vec2(a.cos(), a.sin())
        })
        .collect();
    ui.painter().add(super::lines::line(
        points,
        false,
        egui::Stroke::new(1.5, color),
    ));
}

/// Whether the operating system asks for reduced motion (macOS: the
/// Accessibility setting "Reduce motion"). Elsewhere it is off.
///
/// The answer is cached and read again on a worker thread at most every
/// [`MOTION_REFRESH`], so the window never waits for the system (the
/// first question can take a moment while AppKit loads).
pub fn system_reduce_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, Ordering};
        static REDUCE: AtomicBool = AtomicBool::new(false);
        static ASKED: Mutex<Option<Instant>> = Mutex::new(None);
        let mut asked = ASKED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if asked.is_none_or(|at| at.elapsed() >= MOTION_REFRESH) {
            *asked = Some(Instant::now());
            let spawned = std::thread::Builder::new()
                .name("reduce-motion".into())
                .spawn(|| {
                    let on = objc2_app_kit::NSWorkspace::sharedWorkspace()
                        .accessibilityDisplayShouldReduceMotion();
                    REDUCE.store(on, Ordering::Relaxed);
                });
            // Without a thread the last answer stays.
            drop(spawned);
        }
        REDUCE.load(Ordering::Relaxed)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// How often [`system_reduce_motion`] asks the system again.
pub const MOTION_REFRESH: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows of `detail` laid out as a card's detail, `width` wide.
    fn detail_rows(detail: &str, width: f32) -> Vec<String> {
        let ctx = egui::Context::default();
        super::super::fonts::install(&ctx);
        let mut rows = Vec::new();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let job = detail_job(detail, Color32::WHITE, width);
            let galley = ui.fonts_mut(|f| f.layout_job(job));
            rows = galley.rows.iter().map(|r| r.row.text()).collect();
        });
        // The glyphs drawn for the layout go nowhere.
        out.textures_delta.clear();
        rows
    }

    #[test]
    fn the_detail_wraps_between_words() {
        let detail = crate::ui::sysclip::nothing_usable_text(
            flatcraft_engine::paste::offer::Unusable::Unknown,
        )
        .1;
        let rows = detail_rows(&detail, 180.0);
        assert!(rows.len() > 3, "{rows:?}");
        assert_eq!(rows.concat(), detail, "nothing is lost");
        for pair in rows.windows(2) {
            // A row ends at the end of a word: with its space, or the
            // next row starts with one.
            assert!(
                pair[0].ends_with(' ') || pair[1].starts_with(' '),
                "{rows:?}"
            );
        }
    }

    #[test]
    fn a_long_path_still_breaks_and_is_shown_whole() {
        let path = "/Users/someone/Library/Containers/com.example.app/Data/tmp/Gruppe-0123456789abcdef.tiff";
        let rows = detail_rows(path, 120.0);
        assert!(rows.len() > 1, "{rows:?}");
        assert_eq!(rows.concat(), path);
    }

    #[test]
    fn lifetimes_per_kind() {
        let t0 = Instant::now();
        // A new toast has not been shown yet: no clock was read.
        assert!(Toast::info("new").created.is_none());
        let mut toasts = vec![
            Toast::info("info"),
            Toast::success("Saved"),
            Toast::warning("careful"),
            Toast::error("broken"),
        ];
        for t in &mut toasts {
            t.created = Some(t0);
        }
        assert_eq!(toasts[0].lifetime(), Some(Duration::from_secs(5)));
        assert_eq!(toasts[1].lifetime(), Some(Duration::from_secs(5)));
        assert_eq!(toasts[2].lifetime(), Some(Duration::from_secs(8)));
        assert_eq!(toasts[3].lifetime(), None);
        assert_eq!(
            prune(&mut toasts, t0 + Duration::from_millis(4900)),
            Some(Duration::from_millis(100))
        );
        assert_eq!(toasts.len(), 4);
        assert_eq!(
            prune(&mut toasts, t0 + LIFETIME),
            Some(Duration::from_secs(3))
        );
        assert_eq!(toasts.len(), 2, "info and success are gone");
        assert_eq!(prune(&mut toasts, t0 + WARNING_LIFETIME), None);
        assert_eq!(toasts.len(), 1);
        // An error stays.
        assert_eq!(prune(&mut toasts, t0 + Duration::from_secs(3600)), None);
        assert_eq!(toasts[0].text, "broken");
    }

    #[test]
    fn hovering_pauses_the_clock() {
        let t0 = Instant::now();
        let mut t = Toast::info("saved");
        t.created = Some(t0);
        let s = Duration::from_secs;
        t.set_hovered(true, t0 + s(2));
        // Ten seconds of resting: the clock stands at 2 s.
        assert_eq!(t.age(t0 + s(12)), s(2));
        assert!(!t.expired(t0 + s(12)));
        let mut v = vec![t.clone()];
        assert_eq!(prune(&mut v, t0 + s(12)), None, "no timer while resting");
        t.set_hovered(false, t0 + s(12));
        assert_eq!(t.left(t0 + s(12)), Some(s(3)));
        assert!(t.expired(t0 + s(15)));
    }
}
