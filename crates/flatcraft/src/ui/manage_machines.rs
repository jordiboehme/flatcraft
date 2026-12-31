//! What Machines shows and does ([`super::machines`] draws it): your
//! machines as a list (status dot, name, kind line) and the picked one:
//! its name, its kind as text, where a file or export machine saves
//! ("Always ask" or "In this folder" with Choose...), the import hint of
//! an export preset, and for a plotter FlatCraft drives its blade or its
//! tools ([`super::machines::tools`]). A machine over USB has a Plotter choice:
//! the plotter it is, by serial, from the ones of its model plugged in now
//! (the person's pick only, dimmed with why while its job is being sent or
//! it needs a reset).
//! "Add machine" is a menu grouped by kind: under "Plotter over USB"
//! the plotters plugged in now (a model nobody has cut with yet marked
//! "Untested", one FlatCraft does not know dimmed, one already in the list
//! or a second one without a serial dimmed, one with the person's own
//! copy of its preset a submenu of its presets to cut with), then the file and
//! export kinds, and the developer's kinds only with the Developer switch
//! on. "Remove" asks first when the machine has queued jobs and cancels
//! them, and is dimmed while a job runs on it. The mark of a plotter that
//! needs a reset or Eject is in the lines of what it does now
//! ([`machines_panel::state_lines`]).
//!
//! The Remove question counts as a dialog for the one-dialog rule. Every
//! change is stored at once through [`Machines::update`] under the session
//! lock (the session lock first, then the machines' write lock); the runner
//! is called with the session lock released, but for the checks inside
//! the write of the reset and of the Plotter choice
//! (`FlatCraftApp::clear_reset_mark`, `FlatCraftApp::pick_plotter`; lock
//! order: session, machines write, runner). FlatCraft never makes
//! a folder here: Choose... opens the system's folder picker, where new
//! folders are made.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use egui::{Rect, RichText, Sense, Ui, vec2};
use flatcraft_device::{PresetInfo, Protocol};
use flatcraft_engine::cutlog::CutLog;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{CheckReason, JobState, JobView, StepState};
use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_MARKED};
use flatcraft_engine::machine_tools::{JOB_RUNS, ToolChange, ToolField};
use flatcraft_engine::machines::{
    self, EjectReason, MachineId, MachineKind, Machines, MarkKind, SaveTo,
};
use flatcraft_engine::session::Origin;
use flatcraft_engine::start::RollFrom;

use super::dialog::{Answer, Dialog, Kind};
use super::files::FileRequest;
use super::groups::card;
use super::machines::roll::{self, Roll};
use super::machines::tools;
use super::machines::uses;
use super::machines_panel::{self, Status};
use super::metrics;
use super::settings::set_name;
use super::theme::Tokens;
use super::{FlatCraftApp, Toast, lock};

// ---------------------------------------------------------------- texts

/// The button of the Machines panel that goes to Machines.
pub const OPEN: &str = "Manage machines...";
/// The button in Settings that goes there.
pub const SETTINGS_OPEN: &str = "Go to Machines";
/// The card of both.
pub const OPEN_HINT: &str = "Goes to Machines: your machines with their plotter presets and mats.\nRename one, pick its plotter, its blades and pens, choose where a file machine saves, add one or remove one.";
/// The name field.
pub const NAME: &str = "Name";
const NAME_HINT: &str = "What FlatCraft calls this machine, in the Machine list of the Prepare bar and in the Machines panel.\nPress Enter to keep a new name. Two machines cannot share a name.";
/// "Where to save" and its choices.
pub const WHERE: &str = "Where to save";
pub const ALWAYS_ASK: &str = "Always ask";
const ALWAYS_ASK_HINT: &str =
    "Every send asks where to save its file. Handy when each job goes somewhere else.";
pub const IN_FOLDER: &str = "In this folder";
const IN_FOLDER_HINT: &str =
    "Every send saves into the folder below without asking. One click, one file.";
pub const CHOOSE: &str = "Choose...";
const CHOOSE_HINT: &str = "Opens your computer's folder picker to pick the folder this machine saves into. You can make a new folder there too.";
/// A machine that remembers its folder but has none yet.
pub const NO_FOLDER_YET: &str = "No folder yet. FlatCraft asks the first time you send.";
/// Under "Where to save" with a folder.
pub const MISSING_NOTE: &str = "When the folder is missing, FlatCraft asks where to save.";
/// The Add machine menu and its groups.
pub const ADD: &str = "Add machine";
pub const ADD_HINT: &str = "Adds a machine of the kind you pick, named after it. You can rename it right away.\nA plotter over USB with your own copy of its preset asks which preset to cut with. A kind you have already can be added again, for a second plotter or another folder.";
/// The caption over the presets of a plotter on USB, in its submenu of
/// Add machine.
pub const ADD_WITH_PRESET: &str = "Plotter preset";
pub const USB: &str = "PLOTTER OVER USB";
pub const FILE: &str = "FILE";
pub const EXPORT: &str = "EXPORT FOR ANOTHER PLOTTER";
pub const DEVELOPER: &str = "DEVELOPER";
/// The submenu of the HPGL File Output presets in the File group of Add
/// machine, and its card.
pub const HPGL_MENU: &str = "HPGL file";
pub const HPGL_MENU_CARD: &str = "Plotter commands in HPGL, the language most vinyl cutters read. Pick the form your cutter's software wants. Not sure? Start with File Output (HPGL).";
/// The Format row of a File Output machine: the preset it writes with,
/// and its card.
pub const FORMAT: &str = "Format";
pub const FORMAT_CARD: &str = "The plotter language this machine writes into its files.\nGPGL is what a Silhouette Cameo 1 or 2 reads. HPGL is what most vinyl cutters read, in three forms. The folder stays the same.";
/// The caption at the top of the HPGL submenu. It carries
/// [`HPGL_MENU_CARD`] too: the submenu opens on hover, which hides the
/// card of its button.
pub const HPGL_FORM_CAPTION: &str = "HPGL form";
/// Why the Prepare bar does not add a plotter over USB: Machines adds
/// the very plotter that is plugged in.
pub const USB_WHY: &str = "Plug the plotter in and switch it on, then add it in Machines under Plotter over USB. There FlatCraft sees which plotter it is, so its jobs never go to another one.";
/// Remove and why it is dimmed.
pub const REMOVE: &str = "Remove";
pub const REMOVE_HINT: &str = "Takes this machine out of your list. Its finished jobs stay in the cut log. FlatCraft asks first.";
pub const RUNNING_WHY: &str = "Stop the running job first.";
/// Why Remove is dimmed, and the notice of a click that came too late,
/// while another FlatCraft sends a job to the machine.
pub const REMOVE_ELSEWHERE: &str = "Another FlatCraft window or an agent is sending to this plotter right now. Wait until that job ends, then remove the machine.";
const PICK_ONE: &str = "Pick a machine in the list first.";
/// Why Remove is dimmed while the list is empty.
pub const NOTHING_TO_REMOVE: &str = "There is no machine to remove. Press Add machine to get one.";
/// The button of the Remove question that removes.
pub const REMOVE_CONFIRM: &str = "Remove";
const REMOVE_CONFIRM_HINT: &str = "Cancels its queued jobs and takes the machine out of your list.";
/// Its card about a machine with a mark and no queued job.
const REMOVE_MARKED_HINT: &str =
    "Takes the machine out of your list. FlatCraft forgets what its plotter still needs.";
/// Its card about a machine with neither.
const REMOVE_PLAIN_HINT: &str = "Takes the machine out of your list.";
/// What the question says of a machine with neither: what is lost.
pub const REMOVE_LOSES: &str =
    "Its name, its blade and its folder are gone then. Your plotter presets and your journal stay.";
/// The same about a machine with a list of tools.
pub const REMOVE_LOSES_TOOLS: &str =
    "Its name, its tools and its folder are gone then. Your plotter presets and your journal stay.";
/// What the question says of a machine that needs a reset.
pub const REMOVE_RESET: &str = "A write to its plotter broke off, so the plotter may hold half a command. Switch it off and on before its next job.";
/// The last line of the question about a machine with a mark.
pub const REMOVE_FORGETS: &str = "FlatCraft forgets this when you remove the machine, also when you add the same plotter again. Then nothing stops the next job.";
pub const KEEP_IT: &str = "Keep it";
const KEEP_IT_HINT: &str = "Keeps the machine and its jobs as they are.";
/// The Developer switch in Settings, and its card.
pub const DEVELOPER_SWITCH: &str = "Show developer machines";
pub const DEVELOPER_CARD: &str = "Shows the test machine. It pretends to cut, with real timing, and writes nothing. For developers and screenshots.";
/// The details of a test machine.
const TEST_NOTE: &str =
    "Pretends to cut, with real timing, and writes nothing. No knife moves, no file appears.";
/// The Blade row of a machine FlatCraft drives.
pub const BLADE: &str = "Blade";
/// The Plotter row of a USB machine: which plotter on USB it is.
pub const PLOTTER: &str = "Plotter";
/// The card of [`PLOTTER`].
pub const PLOTTER_HINT: &str = "The plotter on USB that is this machine, by its serial number. FlatCraft sends this machine's jobs to that plotter only.\nPick another one after you swap plotters, or when several of this model are plugged in. Plotters without a serial number cannot be told apart, so they are not listed: connect only one of them at a time.";
/// Why [`PLOTTER`] is dimmed while a job of the machine is being sent.
pub const PLOTTER_BUSY: &str =
    "A job is going to this plotter now. You can pick another plotter once the job ends.";
/// Why [`PLOTTER`] is dimmed while the machine waits for a reset.
pub const PLOTTER_MARKED: &str = "This plotter needs a reset first. Switch it off and on, press \"I turned it off and on again\", then pick another plotter.";
/// Why [`PLOTTER`] is dimmed while the machine has an Eject mark.
pub const PLOTTER_EJECT: &str = "This plotter needs your attention first. Do what the line next to Now says, then pick another plotter.";
/// The Plotter preset row of a USB machine: the preset it cuts with.
pub const PRESET: &str = "Plotter preset";
/// The card of [`PRESET`].
pub const PRESET_HINT: &str = "The preset this machine cuts with: the values FlatCraft sends to the plotter. Pick your own copy to try other values.\nThese are values like the FC value and the speed and force ranges. Only presets made for this plotter model are listed.";
/// Added to the card of [`PRESET`] while the model has only its system
/// preset.
pub const PRESET_ONLY_SYSTEM: &str = "To try other values, press Show its settings.";
/// The Plotter row of a machine with no serial: any one plotter of its
/// model that is plugged in alone.
pub const ANY_PLOTTER: &str = "The one plugged in";
/// The card of the blade's name when the machine takes only one blade.
pub const BLADE_HINT: &str = "The blade in this machine. Your settings belong to a blade: FlatCraft uses the settings you made with the blade that is in the machine.";
/// The card of the blade choice.
pub const BLADE_PICK_HINT: &str = "The blade that is in this machine now. FlatCraft uses the settings you made with it.\nYour settings belong to a blade. Switch back to an earlier one and its settings come back.";
/// The button that marks a fresh blade.
pub const NEW_BLADE: &str = "I put in a new blade";
pub const NEW_BLADE_HINT: &str = "Tells FlatCraft that the blade is fresh. It counts the metres from now on.\nIt keeps the age with your ratings, so an old blade is not mistaken for a hard material.";
/// The line under it while no new blade was marked.
pub const NO_NEW_BLADE: &str = "No new blade marked yet";
/// The line under it with a mark: the metres cut since the day.
pub fn blade_line(metres: f64, day: &str) -> String {
    // An empty sum is -0.0, which would show as "-0.0".
    let metres = if metres == 0.0 { 0.0 } else { metres };
    if metres < 10.0 {
        format!("About {metres:.1} m cut since {day}")
    } else {
        format!("About {metres:.0} m cut since {day}")
    }
}
/// The kind line of a machine whose preset is gone.
pub(crate) const PRESET_GONE: &str = "Its plotter preset is missing";

/// The message when a typed name was refused and dropped.
pub fn kept_name(why: &str, old: &str) -> String {
    format!("{why} The name stays {old}.")
}

/// The title of the Remove question.
pub fn remove_title(name: &str) -> String {
    format!("Remove {name}?")
}

/// What the Remove question says of the mark the machine carries: what its
/// plotter still needs.
pub fn remove_mark(mark: MarkKind) -> &'static str {
    use super::devices::{EJECT_TEXT, END_NOT_SEEN_TEXT};
    match mark {
        MarkKind::PowerCycle => REMOVE_RESET,
        MarkKind::Eject(EjectReason::EndNotSeen) => END_NOT_SEEN_TEXT,
        MarkKind::Eject(_) => EJECT_TEXT,
    }
}

/// The notice when a job started while the question was open.
fn started_meanwhile() -> String {
    format!("A job started on this machine meanwhile, so it stays. {RUNNING_WHY}")
}

/// The line of the Remove question about `n` queued jobs.
pub fn remove_body(n: usize) -> String {
    match n {
        1 => "Its 1 queued job is cancelled.".to_string(),
        n => format!("Its {n} queued jobs are cancelled."),
    }
}

/// The name of a kind's group, in a sentence.
fn group_name(kind: MachineKind) -> &'static str {
    match kind {
        MachineKind::Usb => "Plotter over USB",
        MachineKind::File => "File",
        MachineKind::Export => "Export for another plotter",
        MachineKind::Test => "Developer",
    }
}

/// The heading of a kind's group in the Add machine menu.
fn group_heading(kind: MachineKind) -> &'static str {
    match kind {
        MachineKind::Usb => USB,
        MachineKind::File => FILE,
        MachineKind::Export => EXPORT,
        MachineKind::Test => DEVELOPER,
    }
}

/// The card of a group heading.
fn group_card(kind: MachineKind) -> &'static str {
    match kind {
        MachineKind::Usb => "A plotter on a USB cable. FlatCraft drives its knife itself.",
        MachineKind::File => {
            "The plotter's own commands written to a file, to send later or to look at."
        }
        MachineKind::Export => {
            "A file for another plotter's own software, with a hint on how to bring it in there."
        }
        MachineKind::Test => DEVELOPER_CARD,
    }
}

// ---------------------------------------------------------------- state

/// The state of Machines in the window.
#[derive(Debug, Default)]
pub struct ManageState {
    /// What Machines draws from, read once a frame while it shows
    /// ([`FlatCraftApp::pump_manage`]); `None` elsewhere.
    pub(crate) shown: Option<Shown>,
    /// What the person asked for this frame, done after its drawing
    /// ([`FlatCraftApp::machines_workspace`]).
    pub(crate) asked: Vec<Do>,
    /// Where the picked machine was drawn; `None` while Machines does not
    /// show.
    pub rect: Option<Rect>,
    /// Whether the last file of a machine is still there, looked up once
    /// per visit and again when a job ended, not every frame.
    pub(crate) exists: HashMap<PathBuf, bool>,
    /// The metres the picked machine's blade cut, with what they were
    /// summed for: the whole cut log is walked only when that changed.
    metres: Option<Metres>,
    /// How often the cut log was walked for them.
    walks: usize,
    /// The presets' store revision `shown.offers` was read at.
    offers_at: u64,
    /// The picked machine.
    pub selected: Option<MachineId>,
    /// The picked tool of a machine's list.
    pub(crate) tool: Option<(MachineId, String)>,
    /// What is typed into the fields of the picked tool.
    pub(crate) edit: tools::Edit,
    /// The open "Add a tool" dialog.
    pub(crate) add_tool: Option<tools::AddTool>,
    /// The name field's text, and the machine it belongs to.
    name: String,
    pub(crate) name_of: Option<MachineId>,
    /// Why the name typed and stored with Enter was refused. It shows
    /// under the field while the field has the keys.
    pub error: Option<String>,
    /// Give the name field the keys again in the next frame.
    refocus: bool,
    /// The open Remove question.
    pub remove: Option<RemoveAsk>,
    /// Bring the picked machine into view when the list draws next: on a
    /// new visit and when the pick changed without a click in the list.
    pub(crate) scroll_to_pick: bool,
    /// The tab over the main view.
    pub tab: super::machines::Tab,
    /// The pick the other tabs follow: the machine and its preset. They
    /// show its preset anew only when one of the two changed.
    pub(crate) followed: Option<(MachineId, String)>,
    /// Where each open design goes, so a change of the machines moves none.
    pub(crate) kept: super::machines::designs::Kept,
    /// The machines of the preset whose page shows.
    pub(crate) fits: Option<uses::Fitting>,
    /// A preset was asked for by itself: the next pick does not replace it.
    pub(crate) keep_preset: bool,
    /// The folder each machine had before "Always ask", so "In this
    /// folder" brings it back.
    folders: HashMap<MachineId, PathBuf>,
    /// The presets of each USB plotter model the Add machine menu offers,
    /// by its system preset, with the presets' store revision they were
    /// read at: [`machines::usb_family`] resolves every preset, too much
    /// for every frame.
    families: HashMap<String, (u64, Vec<(String, String)>)>,
}

impl ManageState {
    /// How often the cut log was walked for the metres of a blade.
    pub fn walks(&self) -> usize {
        self.walks
    }

    /// Machines does not show any more. The pick stays, and so do the
    /// folders kept for "In this folder".
    pub(crate) fn leave(&mut self) {
        self.shown = None;
        self.rect = None;
        self.name_of = None;
        self.error = None;
        self.refocus = false;
        self.exists.clear();
        self.metres = None;
        self.edit = tools::Edit::default();
    }

    /// The metres the blade `blade` of machine `m` cut since it was new, by
    /// `log`; `None` for the one blade of a machine without a list.
    fn metres_of(
        &mut self,
        log: &Arc<CutLog>,
        m: &machines::Machine,
        blade: Option<&str>,
    ) -> Option<(f64, String)> {
        let mark = match blade {
            Some(id) => m.tool(id)?.new_blade_at.as_deref()?,
            None => m.new_blade_mark()?,
        };
        let day = super::outcome::day(mark);
        let blade = blade.map(str::to_string);
        if let Some(x) = &self.metres
            && Arc::ptr_eq(&x.log, log)
            && x.machine == m.id
            && x.blade == blade
            && x.mark == mark
        {
            return x.metres.map(|m| (m, day));
        }
        self.walks += 1;
        let metres = machines::blade_cut_m(log, m, blade.as_deref());
        self.metres = Some(Metres {
            log: Arc::clone(log),
            machine: m.id.clone(),
            blade,
            mark: mark.to_string(),
            metres,
        });
        metres.map(|m| (m, day))
    }
}

/// The metres a blade cut, and what they were summed for.
#[derive(Debug)]
struct Metres {
    log: Arc<CutLog>,
    machine: MachineId,
    /// The blade of a machine with a list of tools.
    blade: Option<String>,
    mark: String,
    metres: Option<f64>,
}

/// The Remove question about a machine with queued jobs or a mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveAsk {
    pub machine: MachineId,
    pub name: String,
    /// The jobs that wait for the machine. Only these are cancelled with it.
    pub jobs: Vec<JobId>,
    /// The mark the question tells the person about. Only this one may go
    /// with the machine.
    pub mark: Option<MarkKind>,
}

/// What the person asked for in a frame.
#[derive(Debug)]
pub(crate) enum Do {
    Select(MachineId),
    /// The name typed for a machine; `true` when Enter stored it.
    Rename(MachineId, String, bool),
    SaveTo(MachineId, SaveTo),
    Choose(MachineId),
    Add(String),
    /// A plotter found on USB: the preset to cut with, its serial and its
    /// model (the system preset of its USB ids).
    AddUsb(String, Option<String>, String),
    Remove(MachineId),
    /// The Plotter choice: the serial of the plotter that is the machine.
    PickPlotter(MachineId, Option<String>),
    /// The Plotter preset choice: the preset the machine cuts with.
    PickPreset(MachineId, String),
    /// Where the roll of the machine comes from.
    TurnRoll(MachineId, flatcraft_engine::start::RollFrom),
    /// "Use it for ..." on the page of this preset.
    UsePreset(MachineId, String),
    /// "Show its settings": this preset in Presets.
    ShowPreset(String),
    /// "Save for ...": the changes of the open preset for this machine.
    SaveFor(MachineId),
    /// The Format choice of a File Output machine: the File preset it
    /// writes with.
    Format(MachineId, String),
    /// "I put in a new blade", or "This blade is new" for a tool.
    NewBlade(MachineId, Option<String>),
    /// The blade choice, or "It is in the machine" for a tool.
    PickBlade(MachineId, String),
    /// The answer to "Which blade is in your ...?"
    Blade(MachineId, super::blade_question::Answer),
    /// What was picked in the list of blades for the blade in the machine.
    PickNamed(MachineId, super::machines::blade_picker::Pick),
    OpenAddTool(MachineId),
    SelectTool(MachineId, String),
    /// What was typed for a value of a tool, and whether Enter stored it.
    ChangeTool(MachineId, String, ToolField, String, bool),
    /// Whether a blade has a cap with numbers.
    SetCap(MachineId, String, bool),
    /// The one blade of a machine without a list has a cap with numbers.
    CapOfTheBlade(MachineId),
    RemoveTool(MachineId, String),
    /// Opens a web page (the plotter form of the issue tracker).
    OpenUrl(String),
}

/// One machine as Machines shows it.
#[derive(Debug)]
pub(crate) struct Row {
    pub(crate) id: MachineId,
    pub(crate) name: String,
    kind: Option<MachineKind>,
    /// The preset's name, or why there is none.
    preset: String,
    /// The id of the preset the machine cuts or writes with.
    preset_id: String,
    import_hint: Option<String>,
    save_to: SaveTo,
    status: Status,
    /// The blade or the tools, for a machine FlatCraft drives.
    tools: Option<tools::ToolsRow>,
    /// A job runs on it, is paused, or ran a step: Remove waits.
    busy: bool,
    /// Another FlatCraft sends a job to it: Remove waits too.
    elsewhere: bool,
    /// A plotter of a model nobody has cut with in FlatCraft yet: the
    /// card of its "Untested" mark ([`super::devices::untested_card`]).
    untested: Option<super::devices::Untested>,
    /// The Plotter choice of a machine over USB.
    plotter: Option<PlotterRow>,
    /// The Plotter preset choice of a machine over USB; filled for the
    /// picked machine only (its family is resolved once a frame).
    preset_row: Option<PresetRow>,
    /// Where its roll comes from, for a machine that takes only rolls.
    roll: Option<Roll>,
    /// The Format choices of a File Output machine: the File presets, id
    /// and name. Empty for the other kinds.
    formats: Vec<(String, String)>,
}

impl Row {
    /// The presets that fit the machine: the choices of its Plotter preset
    /// or its Format row, else its own preset.
    pub(crate) fn preset_ids(&self) -> Vec<String> {
        let choices = self
            .preset_row
            .as_ref()
            .map_or(&self.formats, |p| &p.choices);
        if choices.is_empty() {
            return vec![self.preset_id.clone()];
        }
        choices.iter().map(|(id, _)| id.clone()).collect()
    }

    pub(crate) fn kind(&self) -> Option<MachineKind> {
        self.kind
    }

    /// Why the machine keeps its preset now: a job, or a mark.
    pub(crate) fn preset_why(&self) -> Option<&'static str> {
        self.preset_row.as_ref()?.why
    }
}

/// The Plotter preset row of a machine over USB.
#[derive(Debug)]
pub(crate) struct PresetRow {
    /// The id of the preset the machine cuts with.
    current: String,
    /// The presets of its model ([`Machines::presets_for`]): id and name,
    /// the system preset first. Empty when its preset left the family.
    choices: Vec<(String, String)>,
    /// Why the choice waits: a job, or a mark.
    why: Option<&'static str>,
}

/// The Plotter row of a machine over USB.
#[derive(Debug)]
pub(crate) struct PlotterRow {
    /// The serial the machine is bound to, `None` for any one plugged in.
    current: Option<String>,
    /// The serials of the plotters of its model plugged in now that no
    /// other machine has.
    choices: Vec<String>,
    /// Why the choice waits: a job is being sent, or a reset mark.
    why: Option<&'static str>,
}

/// A kind the Add machine menu offers.
#[derive(Debug)]
pub(crate) struct Offer {
    kind: MachineKind,
    preset: PresetInfo,
    /// It writes HPGL: it goes into the HPGL submenu of the File group.
    hpgl: bool,
}

/// A plotter on USB the Add machine menu offers.
#[derive(Debug)]
pub(crate) struct UsbOffer {
    /// The preset's name, or [`super::devices::unknown_model`].
    label: String,
    /// Its USB vendor and product id.
    ids: (u16, u16),
    /// The preset to add it with; `None` for a model FlatCraft does not
    /// know.
    preset: Option<String>,
    /// The presets of its model to add it with ([`machines::usb_family`]):
    /// id and name, the system preset first. Two or more make a submenu.
    /// Filled only for an offer that can be added.
    presets: Vec<(String, String)>,
    /// The models of a USB id that several system presets share
    /// ([`super::devices::presets_of`]): the person picks one, FlatCraft
    /// never does. Empty for an id of one model (or none).
    models: Vec<ModelOffer>,
    /// The board calls itself "CH554_CDC" ([`super::devices::CH554_LATER`]).
    ch554: bool,
    serial: Option<String>,
    /// The card of its "Untested" mark, for a model nobody has cut with
    /// in FlatCraft yet ([`super::devices::untested_card`]).
    untested: Option<super::devices::Untested>,
    /// The machine of the list that is this plotter already.
    taken_by: Option<String>,
    /// A plotter without a serial: the machine of its model without a
    /// serial that is in the list already.
    same_model: Option<String>,
}

/// One model of a USB id that several models share, in Add machine.
#[derive(Debug)]
pub(crate) struct ModelOffer {
    /// Its system preset: id and name.
    id: String,
    name: String,
    /// The presets of its family to add it with ([`machines::usb_family`]),
    /// the system preset first. Two or more make a submenu.
    presets: Vec<(String, String)>,
    /// The card of its "Untested" mark ([`super::devices::untested_card`]).
    untested: Option<super::devices::Untested>,
}

/// True if the plotter `f` is of the model with USB ids `ids`: the same
/// ids, or ids of the same one system preset (a model with two product
/// ids). The models of a shared id ([`super::devices::presets_of`]) count
/// by the exact ids only: FlatCraft cannot tell them apart.
fn same_model(f: &flatcraft_device::link::Found, (vid, pid): (u16, u16)) -> bool {
    use super::devices::presets_of;
    (f.vid, f.pid) == (vid, pid)
        || matches!(
            (presets_of(f.vid, f.pid), presets_of(vid, pid)),
            ([a], [b]) if a == b
        )
}

/// The "Untested" mark of `profile`, `None` for a model
/// someone has cut with in FlatCraft.
fn untested_of(profile: &flatcraft_device::PlotterProfile) -> Option<super::devices::Untested> {
    (!profile.tested).then(|| super::devices::Untested::of(profile.is_send_only()))
}

/// The USB ids of `profile`'s model, `None` for a profile not on USB.
fn usb_ids(profile: &flatcraft_device::PlotterProfile) -> Option<(u16, u16)> {
    match profile.transport {
        flatcraft_device::TransportSpec::Usb { vid, pid } => Some((vid, pid)),
        _ => None,
    }
}

/// A serial that is set and not blank.
fn serial_of(serial: Option<&String>) -> Option<&str> {
    serial.map(String::as_str).filter(|x| !x.trim().is_empty())
}

/// Whether job `j` started on its machine: it runs, is paused, or ran a
/// step already.
fn started(j: &JobView) -> bool {
    matches!(j.state, JobState::Running { .. } | JobState::Paused { .. })
        || (j.state.is_active() && j.steps.iter().any(|(_, s)| *s != StepState::Pending))
}

/// What the machine list, the bar and the details draw from.
#[derive(Debug)]
pub(crate) struct Shown {
    pub rows: Vec<Row>,
    pub offers: Vec<Offer>,
    /// The plotters plugged in now.
    pub usb: Vec<UsbOffer>,
    /// The Developer switch is on.
    pub developer: bool,
}

/// The rows and the Add machine offers, read under the session lock. The
/// offers are read again only when the presets or the switch changed.
pub(crate) fn read(app: &mut FlatCraftApp) -> Shown {
    let jobs = app.ui.machines.jobs();
    let before = app.ui.manage.shown.take();
    let s = lock(&app.session);
    // Lock order: session, watch. Only the last listing is read here.
    let watch = flatcraft_engine::devices::lock(&s.devices);
    let developer = s.prefs.developer;
    let infos: Vec<PresetInfo> = s
        .profiles
        .plotters()
        .into_iter()
        .chain(s.profiles.developer_plotters())
        .filter(|p| !p.simulator)
        .collect();
    let log = s.cut_log();
    // The Silhouette plotters and the printer-class HPGL cutters.
    let found: Vec<&flatcraft_device::link::Found> = watch
        .found()
        .iter()
        .filter(|f| {
            flatcraft_device::link::SILHOUETTE_VENDORS.contains(&f.vid)
                || flatcraft_device::link::HPGL_PRINTER_IDS.contains(&(f.vid, f.pid))
        })
        .collect();
    // The machines over USB: name, serial and the USB ids of their model.
    let mut usb_machines: Vec<(&machines::Machine, (u16, u16))> = Vec::new();
    let revision = s.profiles.revision();
    let offers = match before {
        Some(b) if b.developer == developer && app.ui.manage.offers_at == revision => b.offers,
        _ => offers(&s, &infos, developer),
    };
    app.ui.manage.offers_at = revision;
    // The formats a File Output machine can write: the File presets (the
    // test machine is of kind Test, so never among them).
    let formats: Vec<(String, String)> = offers
        .iter()
        .filter(|o| o.kind == MachineKind::File)
        .map(|o| (o.preset.id.clone(), o.preset.name.clone()))
        .collect();
    let mut rows = Vec::new();
    for m in &s.machines.list {
        let profile = s.profiles.plotter(&m.profile_id).ok();
        let kind = profile.as_ref().map(machines::kind);
        let mine: Vec<&JobView> = jobs
            .iter()
            .filter(|j| j.machine == m.id && j.state.is_active())
            .collect();
        // The test machine is the developer's: hidden while the switch is
        // off, unless it has a job to deal with.
        if kind == Some(MachineKind::Test) && !developer && mine.is_empty() {
            continue;
        }
        let info = infos.iter().find(|p| p.id == m.profile_id);
        let active: Vec<JobView> = mine.iter().map(|j| (*j).clone()).collect();
        let sending = app.devices.sending.contains(&m.id);
        let elsewhere = app.devices.elsewhere.contains(&m.id);
        // Why its preset cannot change now.
        let held = if sending || elsewhere || !mine.is_empty() {
            Some(PRESET_BUSY)
        } else if m.has_mark() {
            Some(PRESET_MARKED)
        } else {
            None
        };
        let reset = machines_panel::shows_reset(m, sending || elsewhere);
        let idle = match &profile {
            Some(p) if kind == Some(MachineKind::Usb) => {
                let plug = machines_panel::Plug::of(&watch, m, p, sending, elsewhere);
                let mark = machines_panel::shown_mark(m, sending, elsewhere);
                machines_panel::idle_status(plug, mark)
            }
            Some(_) => Status::Ready,
            // A machine whose preset is gone reaches no plotter.
            None => {
                let mark = machines_panel::shown_mark(m, sending, elsewhere);
                machines_panel::idle_status(machines_panel::Plug::NotConnected, mark)
            }
        };
        let ids = profile
            .as_ref()
            .filter(|_| kind == Some(MachineKind::Usb))
            .and_then(usb_ids);
        if let Some(ids) = ids {
            usb_machines.push((m, ids));
        }
        rows.push(Row {
            id: m.id.clone(),
            name: m.name.clone(),
            kind,
            preset: match (&profile, info) {
                (_, Some(i)) => i.name.clone(),
                (Some(p), None) => p.name.clone(),
                (None, None) => PRESET_GONE.to_string(),
            },
            preset_id: m.profile_id.clone(),
            import_hint: info.and_then(|i| i.import_hint.clone()),
            save_to: m.saving(),
            status: machines_panel::status_of(&active, idle),
            tools: profile
                .as_ref()
                .filter(|p| machines::kind(p) != MachineKind::Export)
                .map(|p| {
                    // As the engine decides, not by the window's copy of
                    // the jobs.
                    let why = (s.jobs.cutting_on(&m.id) || elsewhere).then_some(JOB_RUNS);
                    tools::read(&s, m, p, why)
                }),
            busy: sending || mine.iter().any(|j| started(j)),
            elsewhere,
            untested: profile
                .as_ref()
                .filter(|_| kind == Some(MachineKind::Usb))
                .and_then(untested_of),
            plotter: ids.map(|_| PlotterRow {
                current: serial_of(m.serial.as_ref()).map(str::to_string),
                choices: Vec::new(),
                why: if sending || elsewhere {
                    Some(PLOTTER_BUSY)
                } else if reset {
                    Some(PLOTTER_MARKED)
                } else if m.has_mark() {
                    Some(PLOTTER_EJECT)
                } else {
                    None
                },
            }),
            preset_row: (kind == Some(MachineKind::Usb)).then(|| PresetRow {
                current: m.profile_id.clone(),
                choices: Vec::new(),
                why: held,
            }),
            roll: profile.as_ref().and_then(RollFrom::of).map(|now| Roll {
                machine: m.id.clone(),
                now,
                why: held.or_else(|| roll::page_waits(&app.ui.profiles, &m.profile_id)),
            }),
            formats: if kind == Some(MachineKind::File) {
                formats.clone()
            } else {
                Vec::new()
            },
        });
    }
    // The Plotter preset choices of the machine the details show (the
    // picked one, else the first): its model's family is resolved here,
    // once a frame, not for every machine.
    let shown = app
        .ui
        .manage
        .selected
        .as_ref()
        .filter(|id| rows.iter().any(|r| &r.id == *id))
        .or_else(|| rows.first().map(|r| &r.id))
        .cloned();
    if let Some(row) = shown
        .as_ref()
        .and_then(|id| rows.iter_mut().find(|r| &r.id == id))
        && let Some(p) = &mut row.preset_row
    {
        p.choices = s
            .machines
            .presets_for(&s.profiles, &row.id)
            .into_iter()
            .map(|i| (i.id, i.name))
            .collect();
    }
    // The metres since its new blade, for that machine only too.
    if let Some(id) = &shown
        && let Some(m) = s.machines.get(id)
        && let Some(tools) = rows
            .iter_mut()
            .find(|r| &r.id == id)
            .and_then(|r| r.tools.as_mut())
    {
        let manage = &mut app.ui.manage;
        let picked = manage.tool.as_ref().filter(|(of, _)| of == id);
        let picked = picked.map(|(_, tool)| tool.clone());
        if let Some(blade) = &mut tools.one {
            blade.since = manage.metres_of(&log, m, None);
        } else if let Some(line) = tools
            .list
            .iter_mut()
            .find(|l| l.kind == tools::LineKind::Blade && Some(&l.id) == picked.as_ref())
        {
            line.since = manage.metres_of(&log, m, Some(&line.id));
        }
    }
    // The Plotter choices: the plotters of each machine's model plugged in
    // now, with a serial that no other machine has.
    for row in &mut rows {
        let Some(plotter) = &mut row.plotter else {
            continue;
        };
        let Some((_, ids)) = usb_machines.iter().find(|(m, _)| m.id == row.id) else {
            continue;
        };
        for f in found.iter().filter(|f| same_model(f, *ids)) {
            let Some(x) = serial_of(f.serial.as_ref()) else {
                continue;
            };
            let other = usb_machines.iter().any(|(m, _)| {
                m.id != row.id
                    && serial_of(m.serial.as_ref()).is_some_and(|y| y.eq_ignore_ascii_case(x))
            });
            if !other && !plotter.choices.iter().any(|c| c.eq_ignore_ascii_case(x)) {
                plotter.choices.push(x.to_string());
            }
        }
    }
    // The plotters plugged in now, by the last poll.
    let families = &mut app.ui.manage.families;
    let listed = s.profiles.plotters();
    let name_of = |id: &str, profile: Option<&flatcraft_device::PlotterProfile>| {
        listed
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.name.clone())
            .or_else(|| profile.map(|p| p.name.clone()))
    };
    let mut usb: Vec<UsbOffer> = found
        .iter()
        .map(|f| {
            let all = super::devices::presets_of(f.vid, f.pid);
            // A USB id of several models: the person picks the model.
            let models: Vec<ModelOffer> = if all.len() > 1 {
                all.iter()
                    .filter_map(|id| {
                        let profile = s.profiles.plotter(id).ok()?;
                        Some(ModelOffer {
                            id: profile.id.clone(),
                            name: name_of(id, Some(&profile))?,
                            presets: Vec::new(),
                            untested: untested_of(&profile),
                        })
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let id = match all {
                [one] => Some(*one),
                _ => None,
            };
            let profile = id.and_then(|id| s.profiles.plotter(id).ok());
            let serial = f.serial.clone().filter(|x| !x.trim().is_empty());
            let label = match (id, &profile) {
                _ if !models.is_empty() => super::devices::usb_printer_label(f),
                (Some(id), Some(p)) => name_of(id, Some(p)).unwrap_or_else(|| p.name.clone()),
                _ => super::devices::unknown_model(f.vid, f.pid),
            };
            // Two of one model: the serial (or the port) tells them apart.
            let twins = !all.is_empty()
                && found
                    .iter()
                    .filter(|g| same_model(g, (f.vid, f.pid)))
                    .count()
                    > 1;
            let label = match (&serial, twins) {
                (Some(x), true) => format!("{label} ({x})"),
                (None, true) => format!("{label} ({})", f.port),
                _ => label,
            };
            UsbOffer {
                label,
                ids: (f.vid, f.pid),
                preset: profile.as_ref().map(|p| p.id.clone()),
                presets: Vec::new(),
                untested: profile.as_ref().and_then(untested_of).or_else(|| {
                    let some = models.iter().find_map(|m| m.untested)?;
                    let all = models.iter().all(|m| m.untested.is_some());
                    Some(if all {
                        some
                    } else {
                        super::devices::Untested::Some
                    })
                }),
                models,
                ch554: f.strings.product.as_deref() == Some("CH554_CDC"),
                taken_by: serial.as_ref().and_then(|x| {
                    s.machines
                        .list
                        .iter()
                        .find(|m| {
                            m.serial
                                .as_deref()
                                .is_some_and(|y| y.eq_ignore_ascii_case(x))
                        })
                        .map(|m| m.name.clone())
                }),
                // Two plotters without a serial cannot be told apart: no
                // second machine of the model without one.
                same_model: serial.is_none().then_some(()).and_then(|()| {
                    usb_machines
                        .iter()
                        .find(|(m, ids)| {
                            serial_of(m.serial.as_ref()).is_none() && same_model(f, *ids)
                        })
                        .map(|(m, _)| m.name.clone())
                }),
                serial,
            }
        })
        .collect();
    // The presets of each offer that can be added (of each model of a
    // shared id), by its model's family.
    let mut family = |root: &str| {
        let fresh = families.get(root).is_some_and(|(r, _)| *r == revision);
        if !fresh {
            let list = machines::usb_family(&s.profiles, root)
                .into_iter()
                .map(|i| (i.id, i.name))
                .collect();
            families.insert(root.to_string(), (revision, list));
        }
        families[root].1.clone()
    };
    for o in usb
        .iter_mut()
        .filter(|o| o.taken_by.is_none() && o.same_model.is_none())
    {
        if let Some(root) = &o.preset {
            o.presets = family(root);
        }
        for m in &mut o.models {
            m.presets = family(&m.id);
        }
    }
    Shown {
        rows,
        offers,
        usb,
        developer,
    }
}

/// The serial of the first plotter of `model` (its built-in preset) that is
/// plugged in and no machine yet. Else the machine that is the plotter
/// plugged in, or `None` while there is none of the model.
pub(crate) fn free_plotter(
    usb: &[UsbOffer],
    model: &str,
) -> Result<Option<String>, Option<String>> {
    let mine = || {
        usb.iter().filter(|o| {
            o.preset.as_deref() == Some(model) || o.models.iter().any(|m| m.id == model)
        })
    };
    let owner = |o: &UsbOffer| o.taken_by.clone().or_else(|| o.same_model.clone());
    match mine().find(|o| owner(o).is_none()) {
        Some(o) => Ok(o.serial.clone()),
        None => Err(mine().find_map(owner)),
    }
}

/// The kinds the Add machine menu offers, from the presets `infos`.
fn offers(
    s: &flatcraft_engine::session::Session,
    infos: &[PresetInfo],
    developer: bool,
) -> Vec<Offer> {
    infos
        .iter()
        .filter(|p| developer || !p.developer)
        .filter_map(|p| {
            let profile = s.profiles.plotter(&p.id).ok()?;
            Some(Offer {
                kind: machines::kind(&profile),
                preset: p.clone(),
                hpgl: matches!(profile.protocol, Protocol::Hpgl { .. }),
            })
        })
        .collect()
}

// ---------------------------------------------------------------- sizes

/// The label column of the details.
const LABEL_W: f32 = metrics::LABEL_MAX;

// ---------------------------------------------------------------- drawing

/// The id of the name field.
fn name_id() -> egui::Id {
    egui::Id::unique("flatcraft-manage-machines-name")
}

/// Picks a machine when none is picked or the picked one left, and fills
/// the name field.
pub(crate) fn settle(ctx: &egui::Context, st: &mut ManageState, rows: &[Row]) {
    // The first one when none is picked (or it left).
    if picked(st, rows).is_none() {
        st.selected = rows.first().map(|r| r.id.clone());
    }
    // Also while the field loses the focus in this frame (Shift+Tab): it
    // hands over what was typed when it is drawn.
    let typing = ctx.memory(|m| m.has_focus(name_id()) || m.had_focus_last_frame(name_id()));
    if let Some(row) = picked(st, rows)
        && (st.name_of.as_ref() != Some(&row.id) || (!typing && st.error.is_none()))
    {
        if st.name_of.as_ref() != Some(&row.id) {
            st.error = None;
        }
        st.name.clone_from(&row.name);
        st.name_of = Some(row.id.clone());
    }
}

/// The row of the picked machine.
pub(crate) fn picked<'a>(st: &ManageState, rows: &'a [Row]) -> Option<&'a Row> {
    let id = st.selected.as_ref()?;
    rows.iter().find(|r| &r.id == id)
}

/// Why Remove is dimmed.
pub(crate) fn remove_why(row: Option<&Row>, rows: &[Row]) -> Option<&'static str> {
    match row {
        None if rows.is_empty() => Some(NOTHING_TO_REMOVE),
        None => Some(PICK_ONE),
        Some(r) if r.busy => Some(RUNNING_WHY),
        Some(r) if r.elsewhere => Some(REMOVE_ELSEWHERE),
        Some(_) => None,
    }
}

/// The machines, one row each; a click picks one. A click on the picked
/// one counts too: it brings its preset back into the other tabs.
pub(crate) fn list_ui(ui: &mut Ui, t: &Tokens, st: &ManageState, rows: &[Row], out: &mut Vec<Do>) {
    // A row's fill reaches SPACE_4 past its text on every side, so the
    // fills meet and never cover each other's lines.
    ui.spacing_mut().item_spacing.y = metrics::SPACE_8;
    for r in rows {
        let on = st.selected.as_ref() == Some(&r.id);
        let resp = list_row(ui, t, r, on);
        if on && st.scroll_to_pick {
            resp.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
        }
        if resp.clicked() {
            out.push(Do::Select(r.id.clone()));
        }
    }
}

/// One machine in the list: its status dot, its name and its kind line.
/// Returns the whole row.
fn list_row(ui: &mut Ui, t: &Tokens, r: &Row, on: bool) -> egui::Response {
    let bg = ui.painter().add(egui::Shape::Noop);
    let inner = ui.horizontal_top(|ui| {
        ui.set_width(ui.available_width());
        machines_panel::dot(ui, t, r.status);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(&r.name).color(t.text));
            ui.label(
                RichText::new(&r.preset)
                    .font(metrics::secondary())
                    .color(t.text_dim),
            );
            if r.untested.is_some() {
                ui.label(
                    RichText::new(super::devices::UNTESTED)
                        .font(metrics::caption())
                        .color(t.warn_text),
                );
            }
        });
    });
    let rect = inner.response.rect.expand(metrics::SPACE_4);
    let resp = ui.interact(
        rect,
        egui::Id::unique(("flatcraft-manage-row", &r.id.0)),
        Sense::click(),
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &r.name));
    let fill = if on {
        t.accent_machines.gamma_multiply(0.25)
    } else if resp.hovered() {
        t.surface
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter()
        .set(bg, egui::Shape::rect_filled(rect, t.radius, fill));
    let kind = r.kind.map_or(PRESET_GONE, group_name);
    let text = row_card(kind, &r.preset, r.untested);
    card(&resp, &r.name, &text, None, true);
    resp
}

/// The card of a machine's row: its kind and its preset, and what its mark
/// "Untested" means, if it has one.
pub fn row_card(kind: &str, preset: &str, untested: Option<super::devices::Untested>) -> String {
    use super::devices::{PANEL_SETS, TURNED, UNTESTED, Untested};
    let preset = super::groups::kept(preset);
    let text = format!("{kind}: {preset}. A click shows it on the right, where you can change it.");
    let Some(u) = untested else {
        return text;
    };
    let more = match u {
        Untested::SendOnly => format!("{} {} {TURNED} {PANEL_SETS}", u.nobody(), u.test()),
        _ => super::groups::full(u.card()),
    };
    super::groups::with_note(&format!("{text}\n{more}"), &format!(" {UNTESTED}."))
}

/// A label in the details' label column.
pub(crate) fn label(ui: &mut Ui, t: &Tokens, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, metrics::CONTROL), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        metrics::body(),
        t.text_dim,
    );
}

/// A value that is text and no control: its first line stands on the line
/// of its [`label`].
pub(crate) fn text_value<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        let line = metrics::line_height(ui, &metrics::body());
        ui.add_space((metrics::CONTROL - line) / 2.0);
        add(ui)
    })
    .inner
}

/// The picked machine: name, kind, where to save, the import hint.
pub(crate) fn details_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut ManageState,
    row: &Row,
    out: &mut Vec<Do>,
) {
    let name_id = name_id();
    ui.spacing_mut().item_spacing.y = metrics::ROW_GAP;
    // Name.
    ui.horizontal_top(|ui| {
        label(ui, t, NAME);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            if std::mem::take(&mut st.refocus) {
                // A refused name: the field keeps the keys for a fix.
                ui.memory_mut(|m| m.request_focus(name_id));
            }
            let r = ui.add(
                egui::TextEdit::singleline(&mut st.name)
                    .id(name_id)
                    .desired_width(metrics::SETTINGS_COMBO_WIDTH),
            );
            set_name(ui, &r, NAME);
            card(&r, NAME, NAME_HINT, None, false);
            if r.lost_focus() {
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    // Escape puts the stored name back.
                    st.name.clone_from(&row.name);
                    st.error = None;
                } else if st.name != row.name {
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    out.push(Do::Rename(row.id.clone(), st.name.clone(), enter));
                }
            }
            if let Some(e) = &st.error {
                ui.add(egui::Label::new(RichText::new(e).color(t.warn_text)).wrap());
            }
        });
    });
    // Kind.
    ui.horizontal_top(|ui| {
        label(ui, t, "Kind");
        let kind = match row.kind {
            Some(k) => format!("{}: {}", group_name(k), row.preset),
            None => row.preset.clone(),
        };
        text_value(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.add(egui::Label::new(RichText::new(kind).color(t.text)).wrap());
                if let Some(untested) = row.untested {
                    machines_panel::untested(ui, t, untested.card());
                }
            });
        });
    });
    if !row.formats.is_empty() {
        format_ui(ui, t, row, out);
    }
    if let Some(p) = &row.plotter {
        plotter_ui(ui, t, row, p, out);
    }
    if let Some(p) = &row.preset_row {
        preset_ui(ui, t, row, p, out);
    }
    if let Some(r) = &row.roll {
        roll::row(ui, t, r, out);
    }
    if let Some(tools) = &row.tools {
        tools::ui(ui, t, st, &row.id, tools, out);
    }
    match row.kind {
        Some(MachineKind::File | MachineKind::Export) => where_to_save(ui, t, st, row, out),
        Some(MachineKind::Test) => {
            ui.horizontal_top(|ui| {
                label(ui, t, "");
                text_value(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(TEST_NOTE).color(t.text_dim)).wrap());
                });
            });
        }
        _ => {}
    }
    if let Some(hint) = &row.import_hint {
        ui.horizontal_top(|ui| {
            label(ui, t, "Import");
            text_value(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(hint).color(t.text_dim)).wrap());
            });
        });
    }
}

/// The Plotter row of a machine over USB: the serial of its plotter, a
/// choice of the ones of its model plugged in now.
fn plotter_ui(ui: &mut Ui, t: &Tokens, row: &Row, p: &PlotterRow, out: &mut Vec<Do>) {
    ui.horizontal_top(|ui| {
        label(ui, t, PLOTTER);
        let shown = p.current.as_deref().unwrap_or(ANY_PLOTTER);
        let differs = |x: &str| {
            p.current
                .as_deref()
                .is_none_or(|c| !c.eq_ignore_ascii_case(x))
        };
        if p.choices.iter().any(|x| differs(x)) {
            let r = ui
                .add_enabled_ui(p.why.is_none(), |ui| {
                    egui::ComboBox::from_id_salt(("flatcraft-manage-plotter", &row.id.0))
                        .selected_text(shown)
                        .width(metrics::SETTINGS_COMBO_WIDTH)
                        .show_ui(ui, |ui| {
                            for x in &p.choices {
                                if ui.selectable_label(!differs(x), x).clicked() && differs(x) {
                                    out.push(Do::PickPlotter(row.id.clone(), Some(x.clone())));
                                }
                            }
                        })
                        .response
                })
                .inner;
            set_name(ui, &r, PLOTTER);
            card(&r, PLOTTER, PLOTTER_HINT, p.why, false);
        } else {
            let text = egui::Label::new(RichText::new(shown).color(t.text)).sense(Sense::hover());
            let r = text_value(ui, |ui| ui.add(text));
            set_name(ui, &r, PLOTTER);
            card(&r, PLOTTER, PLOTTER_HINT, p.why, false);
        }
    });
}

/// The Format row of a File Output machine: a choice of the File presets.
fn format_ui(ui: &mut Ui, t: &Tokens, row: &Row, out: &mut Vec<Do>) {
    ui.horizontal_top(|ui| {
        label(ui, t, FORMAT);
        let current = &row.preset_id;
        let r = egui::ComboBox::from_id_salt(("flatcraft-manage-format", &row.id.0))
            .selected_text(row.preset.as_str())
            .width(metrics::SETTINGS_COMBO_WIDTH)
            .show_ui(ui, |ui| {
                for (id, name) in &row.formats {
                    let on = id == current;
                    if ui.selectable_label(on, name).clicked() && !on {
                        out.push(Do::Format(row.id.clone(), id.clone()));
                    }
                }
            })
            .response;
        set_name(ui, &r, FORMAT);
        card(&r, FORMAT, FORMAT_CARD, None, false);
    });
}

/// The accessible text of the Plotter preset row without a choice, for
/// the preset named `name`.
pub fn preset_line(name: &str) -> String {
    format!("{PRESET}: {name}")
}

/// The card of the preset `preset` (its name) in the submenu of the
/// plotter on USB `label` in Add machine.
pub fn add_preset_card(preset: &str, label: &str) -> String {
    let preset = crate::ui::groups::kept(preset);
    let label = crate::ui::groups::kept(label);
    format!(
        "Adds {label} as a machine that cuts with the preset {preset}. You can change the preset later in Machines."
    )
}

/// The Plotter preset row of a machine over USB: a choice of its model's
/// presets when there are two or more, else the preset's name with a card
/// that says how to try other values. "Show its settings" beside it.
fn preset_ui(ui: &mut Ui, t: &Tokens, row: &Row, p: &PresetRow, out: &mut Vec<Do>) {
    ui.horizontal_top(|ui| {
        label(ui, t, PRESET);
        let shown = p
            .choices
            .iter()
            .find(|(id, _)| *id == p.current)
            .map_or(row.preset.as_str(), |(_, name)| name.as_str());
        if p.choices.len() > 1 {
            let r = ui
                .add_enabled_ui(p.why.is_none(), |ui| {
                    egui::ComboBox::from_id_salt(("flatcraft-manage-preset", &row.id.0))
                        .selected_text(shown)
                        .width(metrics::SETTINGS_COMBO_WIDTH)
                        .show_ui(ui, |ui| {
                            for (id, name) in &p.choices {
                                let on = *id == p.current;
                                if ui.selectable_label(on, name).clicked() && !on {
                                    out.push(Do::PickPreset(row.id.clone(), id.clone()));
                                }
                            }
                        })
                        .response
                })
                .inner;
            set_name(ui, &r, PRESET);
            card(&r, PRESET, PRESET_HINT, p.why, false);
        } else {
            // Only the system preset: the card says how to try others. A
            // preset that left its model's family has no choice at all.
            let hint = if p.choices.is_empty() {
                PRESET_HINT.to_string()
            } else {
                crate::ui::groups::with_more(PRESET_HINT, PRESET_ONLY_SYSTEM)
            };
            let text = egui::Label::new(RichText::new(shown).color(t.text)).sense(Sense::hover());
            let r = text_value(ui, |ui| ui.add(text));
            // A label's accessible text is its value: the row's name and
            // the preset, as the row reads.
            let text = preset_line(shown);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
            card(&r, PRESET, &hint, None, false);
        }
        let r = ui.button(uses::SHOW);
        card(&r, uses::SHOW, uses::SHOW_CARD, None, false);
        if r.clicked() {
            out.push(Do::ShowPreset(p.current.clone()));
        }
    });
}

/// "Where to save" of a file or export machine.
fn where_to_save(ui: &mut Ui, t: &Tokens, st: &mut ManageState, row: &Row, out: &mut Vec<Do>) {
    ui.horizontal_top(|ui| {
        label(ui, t, WHERE);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            let asks = row.save_to == SaveTo::Ask;
            let r = ui.radio(asks, ALWAYS_ASK);
            card(&r, ALWAYS_ASK, ALWAYS_ASK_HINT, None, false);
            if r.clicked() && !asks {
                if let SaveTo::Remember(Some(p)) = &row.save_to {
                    st.folders.insert(row.id.clone(), p.clone());
                }
                out.push(Do::SaveTo(row.id.clone(), SaveTo::Ask));
            }
            let r = ui.radio(!asks, IN_FOLDER);
            card(&r, IN_FOLDER, IN_FOLDER_HINT, None, false);
            if r.clicked() && asks {
                let folder = st.folders.get(&row.id).cloned();
                out.push(Do::SaveTo(row.id.clone(), SaveTo::Remember(folder)));
            }
            if let SaveTo::Remember(folder) = &row.save_to {
                let text = folder
                    .as_ref()
                    .map_or_else(|| NO_FOLDER_YET.to_string(), |p| p.display().to_string());
                let ink = if folder.is_some() { t.text } else { t.text_dim };
                ui.add(egui::Label::new(RichText::new(text).color(ink)).wrap());
            }
            let r = ui.button(CHOOSE);
            card(&r, CHOOSE, CHOOSE_HINT, None, false);
            if r.clicked() {
                out.push(Do::Choose(row.id.clone()));
            }
            if matches!(row.save_to, SaveTo::Remember(Some(_))) {
                ui.add(
                    egui::Label::new(
                        RichText::new(MISSING_NOTE)
                            .font(metrics::secondary())
                            .color(t.text_dim),
                    )
                    .wrap(),
                );
            }
        });
    });
}

/// The entries of the Add machine menu, without its button: the plotters
/// on USB, then the other kinds, grouped, the developer's only with the
/// Developer switch on.
pub(crate) fn add_items(ui: &mut Ui, t: &Tokens, shown: &Shown, out: &mut Vec<Do>) {
    heading(ui, t, MachineKind::Usb);
    usb_offers(ui, t, &shown.usb, out);
    let mut kinds = vec![MachineKind::File, MachineKind::Export];
    if shown.developer {
        kinds.push(MachineKind::Test);
    }
    for kind in kinds {
        let mine: Vec<&Offer> = shown.offers.iter().filter(|o| o.kind == kind).collect();
        if mine.is_empty() {
            continue;
        }
        ui.separator();
        heading(ui, t, kind);
        let (hpgl, plain): (Vec<&Offer>, Vec<&Offer>) = mine.into_iter().partition(|o| o.hpgl);
        for o in plain {
            offer_button(ui, o, out);
        }
        // The HPGL forms in one submenu, so the menu stays short.
        if !hpgl.is_empty() {
            hpgl_menu(ui, t.text_dim, |ui| {
                for o in hpgl {
                    offer_button(ui, o, out);
                }
            });
        }
    }
}

/// The "HPGL file" submenu of the HPGL File Output presets, with the
/// caption "HPGL form" in `caption` ink on top; `items` draws its entries.
/// Add machine here and the Add part of the Prepare bar's Machine list share
/// it.
pub(crate) fn hpgl_menu(ui: &mut Ui, caption: egui::Color32, items: impl FnOnce(&mut Ui)) {
    let r = ui.menu_button(HPGL_MENU, |ui| {
        let c = ui.label(
            RichText::new(HPGL_FORM_CAPTION)
                .font(metrics::caption())
                .color(caption),
        );
        // The submenu opens on hover and hides the button's card: the
        // caption carries it too.
        card(&c, HPGL_MENU, HPGL_MENU_CARD, None, true);
        items(ui);
    });
    keep_in_view(&r.response);
    card(&r.response, HPGL_MENU, HPGL_MENU_CARD, None, true);
}

/// Brings the entry of a list that got the keys into view: egui moves the
/// keys in a list that scrolls, but never the list.
pub(crate) fn keep_in_view(r: &egui::Response) {
    if r.gained_focus() {
        r.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
    }
}

/// The button of a kind in the Add machine menu, with its card.
fn offer_button(ui: &mut Ui, o: &Offer, out: &mut Vec<Do>) {
    let b = ui.add(egui::Button::new(&o.preset.name).frame(false));
    card(
        &b,
        &o.preset.name,
        &format!(
            "Adds a machine called {}. You can rename it.",
            super::groups::kept(&o.preset.name)
        ),
        None,
        true,
    );
    if b.clicked() {
        out.push(Do::Add(o.preset.id.clone()));
    }
}

/// The heading of a kind's group in the Add machine menu, with its card.
fn heading(ui: &mut Ui, t: &Tokens, kind: MachineKind) {
    let h = ui.label(
        RichText::new(group_heading(kind))
            .font(metrics::caption())
            .color(t.text_dim),
    );
    card(&h, group_name(kind), group_card(kind), None, true);
}

/// The plotters on USB in the Add machine menu: each one plugged in now,
/// "Untested" beside a model nobody has cut with yet; a model FlatCraft
/// does not know dimmed, with a line that asks to report its id and a
/// link to the plotter form; one already in the list dimmed; "No plotter
/// found" with what to do while there is none.
fn usb_offers(ui: &mut Ui, t: &Tokens, usb: &[UsbOffer], out: &mut Vec<Do>) {
    use super::devices as d;
    if usb.is_empty() {
        let b = ui.add_enabled(false, egui::Button::new(d::NO_PLOTTER_FOUND).frame(false));
        card(
            &b,
            d::NO_PLOTTER_FOUND,
            d::NO_PLOTTER_DESC,
            Some(&d::not_connected_here()),
            true,
        );
        return;
    }
    for o in usb {
        let taken = o
            .taken_by
            .as_deref()
            .map(d::already_added)
            .or_else(|| o.same_model.as_deref().map(d::same_model_added));
        // A shared USB id is no unknown model: its models are known.
        let known = o.preset.is_some() || !o.models.is_empty();
        let why = match (known, &taken) {
            (false, _) => Some(d::UNKNOWN_WHY),
            (true, Some(t)) => Some(t.as_str()),
            (true, None) => None,
        };
        ui.horizontal(|ui| {
            let text = d::add_card_with(&o.label, o.untested, "");
            if why.is_none() && !o.models.is_empty() {
                // Several models share this USB id: the person picks.
                let pick = d::pick_model_card(o.ch554);
                let r = ui.menu_button(&o.label, |ui| model_menu(ui, t, o, &pick, out));
                card(&r.response, &o.label, &pick, None, true);
            } else if why.is_none() && o.presets.len() > 1 {
                // The person's own copies of its preset: which one to
                // cut with.
                let r = ui.menu_button(&o.label, |ui| {
                    let model = o.preset.as_deref().unwrap_or_default();
                    preset_menu(ui, t, &o.label, model, &o.presets, &o.serial, out);
                });
                card(&r.response, &o.label, &text, None, true);
            } else {
                let b = ui.add_enabled(why.is_none(), egui::Button::new(&o.label).frame(false));
                card(&b, &o.label, &text, why, true);
                if b.clicked()
                    && why.is_none()
                    && let Some(p) = &o.preset
                {
                    out.push(Do::AddUsb(p.clone(), o.serial.clone(), p.clone()));
                }
            }
            if let Some(untested) = o.untested {
                let u = ui.add(
                    egui::Label::new(
                        RichText::new(d::UNTESTED)
                            .font(metrics::caption())
                            .color(t.warn_text),
                    )
                    .sense(Sense::hover()),
                );
                card(&u, d::UNTESTED, untested.card(), None, true);
            }
        });
        if !known {
            let (vid, pid) = o.ids;
            ui.add(
                egui::Label::new(
                    RichText::new(d::unknown_report(vid, pid))
                        .font(metrics::caption())
                        .color(t.text_dim),
                )
                .wrap(),
            );
            let link = ui.link(RichText::new(d::REPORT_MODEL).font(metrics::caption()));
            card(&link, d::REPORT_MODEL, d::REPORT_MODEL_CARD, None, true);
            if link.clicked() {
                out.push(Do::OpenUrl(d::report_url(vid, pid)));
            }
        }
    }
}

/// The submenu of a cutter on a USB id that several models share
/// ([`UsbOffer::models`]): the caption "Which cutter is this?" with its
/// card `pick`, then one entry per model. A model with the person's own
/// copies of its preset is a submenu of its presets
/// ([`preset_menu`]); each entry adds the cutter as a machine of that
/// model.
fn model_menu(ui: &mut Ui, t: &Tokens, o: &UsbOffer, pick: &str, out: &mut Vec<Do>) {
    use super::devices as d;
    let h = ui.label(
        RichText::new(d::PICK_MODEL)
            .font(metrics::caption())
            .color(t.text_dim),
    );
    // The submenu opens on hover and hides the button's card: the
    // caption carries it too.
    card(&h, d::PICK_MODEL, pick, None, true);
    for m in &o.models {
        let more = match m.id == "skycut-makercraft" {
            true => d::SKYCUT_WIDER,
            false => "",
        };
        let text = d::add_card_with(&m.name, m.untested, more);
        if m.presets.len() > 1 {
            let r = ui.menu_button(&m.name, |ui| {
                preset_menu(ui, t, &m.name, &m.id, &m.presets, &o.serial, out);
            });
            card(&r.response, &m.name, &text, None, true);
        } else {
            let b = ui.add(egui::Button::new(&m.name).frame(false));
            card(&b, &m.name, &text, None, true);
            if b.clicked() {
                out.push(Do::AddUsb(m.id.clone(), o.serial.clone(), m.id.clone()));
            }
        }
    }
}

/// The submenu of a plotter on USB (`label`, with `serial`, of the model
/// `model`: its system preset) in Add machine: a caption, then one entry
/// per preset of its model (id and name, the system preset first), each
/// adding the plotter as a machine that cuts with that preset.
fn preset_menu(
    ui: &mut Ui,
    t: &Tokens,
    label: &str,
    model: &str,
    presets: &[(String, String)],
    serial: &Option<String>,
    out: &mut Vec<Do>,
) {
    let h = ui.label(
        RichText::new(ADD_WITH_PRESET)
            .font(metrics::caption())
            .color(t.text_dim),
    );
    card(&h, ADD_WITH_PRESET, PRESET_HINT, None, true);
    for (id, name) in presets {
        let b = ui.add(egui::Button::new(name).frame(false));
        card(&b, name, &add_preset_card(name, label), None, true);
        if b.clicked() {
            out.push(Do::AddUsb(id.clone(), serial.clone(), model.to_string()));
        }
    }
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Does what the person asked for in the machine list, the details or
    /// the Add machine menu. Never call it while holding the session lock.
    pub(crate) fn do_manage(&mut self, ctx: &egui::Context, asked: Vec<Do>) {
        for a in asked {
            match a {
                Do::Select(id) => self.pick_machine_row(id),
                // A click on another machine stored the name already, and
                // a refused one was dropped with its notice.
                Do::Rename(id, ..) if self.ui.manage.name_of.as_ref() != Some(&id) => {}
                Do::Rename(id, name, enter) => match self.rename_machine(&id, &name) {
                    Ok(()) => self.ui.manage.error = None,
                    // Enter: the reason under the field, which keeps the
                    // keys for a fix.
                    Err(why) if enter => {
                        self.ui.manage.error = Some(why);
                        self.ui.manage.refocus = true;
                    }
                    Err(why) => self.drop_typed_name(&id, &why),
                },
                Do::SaveTo(id, to) => self.change_machine(&id, |m| m.save_to = Some(to)),
                Do::Choose(id) => self.choose_folder(&id),
                Do::Add(preset) => self.manage_add(&preset, None),
                Do::AddUsb(preset, serial, model) => {
                    self.add_usb_plotter(&preset, serial, &model);
                }
                Do::Remove(id) => self.ask_remove(&id),
                Do::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
                Do::PickPlotter(id, serial) => self.pick_plotter(&id, serial),
                Do::PickPreset(id, preset) => self.pick_preset(&id, &preset),
                Do::TurnRoll(id, from) => {
                    self.turn_roll(&id, from);
                }
                Do::UsePreset(id, preset) => self.use_shown_preset(&id, &preset),
                Do::ShowPreset(preset) => {
                    // The picked machine stays the picked one.
                    self.ui.manage.tab = super::machines::Tab::Presets;
                    super::profiles_window::show_plotter(&mut self.ui.profiles, preset);
                }
                Do::SaveFor(id) => self.save_for(&id),
                Do::Format(id, preset) => self.pick_format(&id, &preset),
                Do::Blade(id, answer) => self.answer_blade(&id, answer),
                Do::PickNamed(id, picked) => self.pick_named(&id, picked),
                Do::OpenAddTool(id) => self.open_add_tool(&id),
                Do::SelectTool(id, tool) => self.ui.manage.tool = Some((id, tool)),
                Do::ChangeTool(id, tool, field, text, enter) => {
                    self.change_tool(&id, &tool, field, &text, enter);
                }
                Do::SetCap(id, tool, on) => {
                    let change = ToolChange::NumberedCap(on);
                    let done = lock(&self.session).change_tool(&id, &tool, change);
                    if let Err(e) = done {
                        self.toast(Toast::error(e));
                    }
                }
                Do::CapOfTheBlade(id) => {
                    let done = lock(&self.session).give_the_blade_a_cap(&id);
                    match done {
                        Ok(tool) => self.ui.manage.tool = Some((id, tool)),
                        Err(e) => self.toast(Toast::error(e)),
                    }
                }
                Do::RemoveTool(id, tool) => self.remove_tool(&id, &tool),
                Do::NewBlade(id, tool) => {
                    let done = lock(&self.session).mark_new_blade(&id, tool.as_deref());
                    if let Err(e) = done {
                        self.toast(Toast::error(e));
                    }
                }
                Do::PickBlade(id, blade) => {
                    let done = lock(&self.session).put_tool_in(&id, &blade);
                    if let Err(e) = done {
                        self.toast(Toast::error(e));
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    /// Stores `change` to machine `id`, as [`Machines::update`] does, and
    /// takes the fresh machines into the session. A failed write is a
    /// toast; the change still holds in this window.
    fn change_machine(&mut self, id: &MachineId, change: impl FnOnce(&mut machines::Machine)) {
        let written = {
            let mut s = lock(&self.session);
            let dir = s.config_dir.clone();
            let (fresh, written) = Machines::update(&dir, &s.machines, |m| {
                if let Some(m) = m.list.iter_mut().find(|m| &m.id == id) {
                    change(m);
                }
            });
            s.take_machines(fresh);
            written
        };
        if let Err(e) = written {
            self.toast(Toast::error(format!(
                "The change holds for now, but FlatCraft could not store your machines: {e}"
            )));
        }
    }

    /// The Format choice of the File Output machine `id`: it writes with
    /// the File preset `preset_id` from now on; its folder, name and id
    /// stay. The active document on the old preset takes the new one, as a
    /// pick in the Prepare bar does, so the Plan panel plans for the new format
    /// at once. When the old preset is a shipped File Output preset, every
    /// other open document on it follows too, and new documents start on
    /// the new one: the window stores it as the default plotter while that
    /// was the old preset. No agent command
    /// changes the preferences; only this window does.
    pub(crate) fn pick_format(&mut self, id: &MachineId, preset_id: &str) {
        self.set_format(id, preset_id, false);
    }

    /// [`FlatCraftApp::pick_format`]. With `all`, every open design on the
    /// old preset and the default follow, also from a preset of the
    /// person's own: the way back from a copy made for this machine.
    pub(crate) fn set_format(&mut self, id: &MachineId, preset_id: &str, all: bool) {
        // The machine's preset and the active document, read together so
        // they belong to one moment.
        let (old, active) = {
            let s = lock(&self.session);
            let Some(m) = s.machines.get(id) else {
                return;
            };
            (m.profile_id.clone(), s.doc().id())
        };
        if old == preset_id {
            return;
        }
        let new = preset_id.to_string();
        self.change_machine(id, |m| m.profile_id = new);
        self.drop_preset_undo(id);
        // The material machine of the new preset may differ (an HPGL file
        // has none), as for a USB machine's preset.
        let mut failed = None;
        let (move_active, stored) = {
            let mut s = lock(&self.session);
            s.materials.revision += 1;
            // From a user preset only the active document follows, as a
            // pick in the Prepare bar does: other tabs keep the person's own
            // preset, which keeps its own format.
            let shipped = all || machines::shipped_file_output(&s.profiles, &old);
            let others: Vec<u64> = s
                .docs
                .iter()
                .filter(|d| shipped && d.id() != active && d.document.job.plotter_id == old)
                .map(flatcraft_engine::session::DocState::id)
                .collect();
            for doc in others {
                if let Err(e) = s.execute_in(
                    doc,
                    "job.set_plotter",
                    serde_json::json!({ "id": preset_id }),
                    Origin::User,
                ) {
                    failed.get_or_insert(e.to_string());
                }
            }
            let move_active = s
                .doc_index(active)
                .is_ok_and(|i| s.docs[i].document.job.plotter_id == old);
            let stored = (shipped && s.prefs.default_plotter == old)
                .then(|| s.update_prefs(|p| p.default_plotter = preset_id.to_string()));
            (move_active, stored)
        };
        if let Some(e) = failed {
            self.toast(Toast::error(e));
        }
        if let Some(Err(e)) = stored {
            self.toast(Toast::error(format!(
                "New designs start on the new format for now, but FlatCraft could not store it: {e}"
            )));
        }
        if move_active {
            self.run_on(
                active,
                "job.set_plotter",
                serde_json::json!({ "id": preset_id }),
            );
        }
    }

    /// Stores the name typed into the field when it differs from the
    /// machine's. A refused one is dropped, with a message.
    pub(crate) fn store_typed_name(&mut self) {
        let Some(id) = self.ui.manage.name_of.clone() else {
            return;
        };
        let typed = self.ui.manage.name.clone();
        match self.rename_machine(&id, &typed) {
            Ok(()) => self.ui.manage.error = None,
            Err(why) => self.drop_typed_name(&id, &why),
        }
    }

    /// Drops a refused name: the field shows the machine's name again and
    /// a message says why.
    fn drop_typed_name(&mut self, id: &MachineId, why: &str) {
        let old = lock(&self.session).machines.get(id).map(|m| m.name.clone());
        let m = &mut self.ui.manage;
        m.error = None;
        m.refocus = false;
        // The field takes the stored name in the next frame.
        m.name_of = None;
        if let Some(old) = old {
            self.toast(Toast::info(kept_name(why, &old)));
        }
    }

    /// Renames machine `id`, unless another machine has that name or it is
    /// empty: then nothing is stored and the reason comes back. The same
    /// name stores nothing.
    fn rename_machine(&mut self, id: &MachineId, name: &str) -> Result<(), String> {
        {
            let s = lock(&self.session);
            if s.machines.get(id).is_none_or(|m| m.name == name.trim()) {
                return Ok(());
            }
            s.machines.clone().rename(id, name)?;
        }
        let name = name.trim().to_string();
        self.change_machine(id, |m| m.name = name);
        Ok(())
    }

    /// Choose...: the system's folder picker, then the machine saves there.
    fn choose_folder(&mut self, id: &MachineId) {
        let (name, folder) = {
            let s = lock(&self.session);
            match s.machines.get(id) {
                Some(m) => (
                    m.name.clone(),
                    match &m.saving() {
                        SaveTo::Remember(f) => f.clone(),
                        SaveTo::Ask => self.ui.manage.folders.get(id).cloned(),
                    },
                ),
                None => return,
            }
        };
        let req = FileRequest {
            title: format!("Where should {name} save its files?"),
            directory: super::sends::start_dir(folder.as_deref(), self.documents_dir.as_deref()),
            ..FileRequest::default()
        };
        let Some(dir) = self.files.pick_folder(&req) else {
            return;
        };
        self.change_machine(id, |m| {
            m.save_to = Some(SaveTo::Remember(Some(dir.clone())))
        });
        // Its jobs that wait for a folder go on into it, with the session
        // lock released for the runner.
        let runner = Arc::clone(&lock(&self.session).jobs);
        for j in runner.jobs() {
            if &j.machine == id
                && matches!(&j.state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
            {
                match runner.set_folder(j.id, dir.clone(), Origin::User) {
                    Ok(()) => self.sends.resume(j.id),
                    Err(e) => self.toast(Toast::error(super::person_text(&e))),
                }
            }
        }
        self.reload_machines();
    }

    /// The Plotter choice: machine `id` is the plotter with `serial` from
    /// now on (the person's pick only, never an agent's: a machine pointed
    /// at another plotter sends its cuts there).
    ///
    /// Refused while a job of the machine is being sent (the jobs queued
    /// behind it would go to the new plotter with the old one's setup) and
    /// while the machine has a mark (the mark is about the plotter it was
    /// on, and it would guard the new one from then on: the old plotter
    /// would no longer be guarded). Both are checked inside the
    /// machines write, like [`FlatCraftApp::clear_reset_mark`], so a pick
    /// from a frame drawn before the job or the mark is refused too.
    pub fn pick_plotter(&mut self, id: &MachineId, serial: Option<String>) {
        let (refused, written) = {
            let mut s = lock(&self.session);
            let dir = s.config_dir.clone();
            let runner = Arc::clone(&s.jobs);
            let mut refused = None;
            let (fresh, written) = Machines::update(&dir, &s.machines, |all| {
                if runner.sending_on(id) || flatcraft_engine::locks::sending_elsewhere(&dir, id) {
                    refused = Some(PLOTTER_BUSY);
                } else if all.get(id).is_some_and(|m| m.needs_reset) {
                    refused = Some(PLOTTER_MARKED);
                } else if all.get(id).is_some_and(|m| m.has_mark()) {
                    refused = Some(PLOTTER_EJECT);
                } else {
                    all.put_serial(id, serial);
                }
            });
            s.take_machines(fresh);
            (refused, written)
        };
        if let Some(why) = refused {
            self.toast(Toast::warning(why));
        } else if let Err(e) = written {
            self.toast(Toast::error(format!(
                "FlatCraft could not save which plotter this machine is: {e}"
            )));
        }
    }

    /// The Plotter preset choice: machine `id` cuts with the preset
    /// `preset_id` from now on (the person's pick only, never an agent's).
    /// [`flatcraft_engine::session::Session::set_machine_preset`] checks
    /// again that the machine is idle and has no mark, so a pick from a
    /// frame drawn before a job or a mark is refused, with a warning.
    pub fn pick_preset(&mut self, id: &MachineId, preset_id: &str) {
        self.put_preset(id, preset_id);
    }

    /// Add machine for a plotter found on USB with `serial`, of the model
    /// `model` (the system preset of its USB ids): a machine that cuts
    /// with `preset_id`, named after it and picked at once. Nothing is
    /// added unless `preset_id` is of that model's family
    /// ([`machines::usb_family`]): a menu drawn before the presets changed
    /// must not bind the plotter to another model's preset.
    pub fn add_usb_plotter(&mut self, preset_id: &str, serial: Option<String>, model: &str) {
        self.manage_add(preset_id, Some((serial, model)));
    }

    /// Add machine: a machine of preset `preset_id`, picked at once. A
    /// plotter over USB is added only as one found on USB (`usb`: its
    /// serial and its model), never from the preset alone, and only with a
    /// preset of its model's family ([`machines::usb_family`]); it is named
    /// after the preset.
    fn manage_add(&mut self, preset_id: &str, usb_found: Option<(Option<String>, &str)>) {
        let added = {
            let mut s = lock(&self.session);
            let developer = s.prefs.developer;
            let info = s
                .profiles
                .plotters()
                .into_iter()
                .chain(s.profiles.developer_plotters())
                .find(|p| p.id == preset_id && !p.simulator && (developer || !p.developer));
            let usb = s
                .profiles
                .plotter(preset_id)
                .is_ok_and(|p| machines::kind(&p) == MachineKind::Usb);
            // A plotter over USB cuts with a preset of its model's family:
            // the system preset or a copy that still talks to that model.
            let family = usb_found.as_ref().is_none_or(|(_, model)| {
                machines::usb_family(&s.profiles, model)
                    .iter()
                    .any(|i| i.id == preset_id)
            });
            info.filter(|_| usb == usb_found.is_some() && family)
                .map(|info| {
                    let saves = s
                        .profiles
                        .plotter(&info.id)
                        .is_ok_and(|p| machines::saves_files(&p));
                    let mut id = None;
                    let dir = s.config_dir.clone();
                    let serial = usb_found.and_then(|(serial, _)| serial);
                    let (fresh, written) = Machines::update(&dir, &s.machines, |m| {
                        id = Some(m.add_with_serial(&info, saves, serial));
                    });
                    s.take_machines(fresh);
                    (id, written)
                })
        };
        let Some((Some(id), written)) = added else {
            return;
        };
        if let Err(e) = written {
            self.toast(Toast::error(format!(
                "The new machine works for now, but FlatCraft could not save it: {e}"
            )));
        }
        let m = &mut self.ui.manage;
        m.selected = Some(id);
        m.name_of = None;
        m.scroll_to_pick = true;
        // Where its name field is.
        m.tab = super::machines::Tab::Machine;
    }

    /// Remove: always asks first. Nothing while a job runs on it, and only
    /// a notice while another FlatCraft sends to it.
    fn ask_remove(&mut self, id: &MachineId) {
        if self.jobs_on(id).1 {
            return;
        }
        let dir = lock(&self.session).config_dir.clone();
        if flatcraft_engine::locks::sending_elsewhere(&dir, id) {
            self.toast(Toast::warning(REMOVE_ELSEWHERE));
            return;
        }
        let mark = self.mark_now(id);
        self.open_remove(id, mark);
    }

    /// The jobs of machine `id` that are not finished, and whether one of
    /// them started. Never call it while holding the session lock.
    fn jobs_on(&self, id: &MachineId) -> (Vec<JobId>, bool) {
        let runner = Arc::clone(&lock(&self.session).jobs);
        let mut all = runner.jobs();
        all.retain(|j| &j.machine == id && j.state.is_active());
        (all.iter().map(|j| j.id).collect(), all.iter().any(started))
    }

    /// Opens the Remove question about machine `id`, with the jobs that wait
    /// for it now.
    fn open_remove(&mut self, id: &MachineId, mark: Option<MarkKind>) {
        let (jobs, _) = self.jobs_on(id);
        let name = lock(&self.session)
            .machines
            .get(id)
            .map_or_else(String::new, |m| m.name.clone());
        self.ui.manage.remove = Some(RemoveAsk {
            machine: id.clone(),
            name,
            jobs,
            mark,
        });
    }

    /// The mark of machine `id` as the file holds it now: the runner, and
    /// another FlatCraft, save marks there only. The session's copy when
    /// the file cannot be read.
    fn mark_now(&self, id: &MachineId) -> Option<MarkKind> {
        let s = lock(&self.session);
        let read = Machines::read(&s.config_dir);
        let all = read.as_ref().unwrap_or(&s.machines);
        all.get(id).and_then(|m| m.mark())
    }

    /// The Remove question: what the plotter still needs and the queued
    /// jobs, or else what is lost. Enter and Escape keep the machine, only a click removes it.
    pub(crate) fn remove_question(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.ui.manage.remove.clone() else {
            return;
        };
        let t = self.tokens;
        let mut d = Dialog::new(
            "flatcraft-remove-machine",
            Kind::Warning,
            remove_title(&ask.name),
        );
        if let Some(mark) = ask.mark {
            d = d.body(remove_mark(mark)).body(REMOVE_FORGETS);
        }
        if !ask.jobs.is_empty() {
            d = d.body(remove_body(ask.jobs.len()));
        }
        let hint = match (ask.jobs.is_empty(), ask.mark) {
            (false, _) => REMOVE_CONFIRM_HINT,
            (true, Some(_)) => REMOVE_MARKED_HINT,
            (true, None) => {
                let s = lock(&self.session);
                let listed = s.machines.get(&ask.machine);
                let listed = listed.is_some_and(|m| !m.tools.is_empty());
                drop(s);
                d = d.body(if listed {
                    REMOVE_LOSES_TOOLS
                } else {
                    REMOVE_LOSES
                });
                REMOVE_PLAIN_HINT
            }
        };
        let answer = d
            .safe_default()
            .primary(REMOVE_CONFIRM)
            .primary_hint(hint)
            .cancel(KEEP_IT)
            .cancel_hint(KEEP_IT_HINT)
            .show(ctx, &t, |_| {});
        let Some(answer) = answer else { return };
        self.ui.manage.remove = None;
        if answer == Answer::Primary {
            self.cancel_and_remove(&ask);
        }
        ctx.request_repaint();
    }

    /// Cancels the jobs the question named, then removes the machine, with
    /// the session lock released for the runner. Nothing is cancelled when
    /// the machine stays: a job started meanwhile, or another FlatCraft
    /// sends to it. A mark or a job that came while the question was open
    /// is asked about first.
    fn cancel_and_remove(&mut self, ask: &RemoveAsk) {
        let id = &ask.machine;
        let dir = lock(&self.session).config_dir.clone();
        if flatcraft_engine::locks::sending_elsewhere(&dir, id) {
            self.toast(Toast::warning(REMOVE_ELSEWHERE));
            return;
        }
        let (jobs, started) = self.jobs_on(id);
        if started {
            self.toast(Toast::warning(started_meanwhile()));
            return;
        }
        let now = self.mark_now(id);
        let unnamed = jobs.iter().any(|j| !ask.jobs.contains(j));
        if unnamed || (now.is_some() && now != ask.mark) {
            self.open_remove(id, now);
            return;
        }
        let runner = Arc::clone(&lock(&self.session).jobs);
        for j in jobs {
            // It may have started since.
            if runner.get(j).is_some_and(|v| self::started(&v)) {
                continue;
            }
            runner.cancel(j);
            if runner
                .get(j)
                .is_some_and(|v| v.state == JobState::Cancelled)
            {
                self.sends.forget(j);
            }
        }
        if self.jobs_on(id).1 {
            self.toast(Toast::warning(started_meanwhile()));
            return;
        }
        self.remove_machine(id, ask.mark);
    }

    /// Takes machine `id` out of the list, the file and the Prepare bar's
    /// picks. `agreed` is the mark the person was told about: with another
    /// one, or while a job is being sent to the machine, here or by another
    /// FlatCraft, it stays, and the person is asked or told why. The mark
    /// says that the plotter may hold half a command, and a machine added
    /// again starts without one. All of it is checked inside the machines
    /// write, like [`FlatCraftApp::clear_reset_mark`]: a job saves its mark
    /// through the same lock, and it is shown as sending before that.
    pub fn remove_machine(&mut self, id: &MachineId, agreed: Option<MarkKind>) {
        let (sending, unasked, waits, written) = {
            let mut s = lock(&self.session);
            let dir = s.config_dir.clone();
            let runner = Arc::clone(&s.jobs);
            let (mut sending, mut unasked, mut waits) = (None, None, false);
            let (fresh, written) = Machines::update(&dir, &s.machines, |all| {
                let mark = all.get(id).and_then(|m| m.mark());
                if runner.sending_on(id) {
                    sending = Some(RUNNING_WHY);
                } else if flatcraft_engine::locks::sending_elsewhere(&dir, id) {
                    sending = Some(REMOVE_ELSEWHERE);
                } else if mark.is_some() && mark != agreed {
                    unasked = mark;
                } else if runner.machine_summary(id).0 > 0 {
                    waits = true;
                } else {
                    all.remove(id);
                }
            });
            s.take_machines(fresh);
            (sending, unasked, waits, written)
        };
        if let Some(why) = sending {
            self.toast(Toast::warning(why));
            return;
        }
        if unasked.is_some() || waits {
            // A mark or a job nobody was told about.
            let now = self.mark_now(id);
            self.open_remove(id, now);
            return;
        }
        lock(&self.session).forget_machine(id);
        self.drop_preset_undo(id);
        if self.ui.manage.selected.as_ref() == Some(id) {
            self.ui.manage.selected = None;
            self.ui.manage.name_of = None;
        }
        if let Err(e) = written {
            self.toast(Toast::error(format!(
                "The machine is gone for now, but FlatCraft could not store your machines: {e}"
            )));
        }
    }
}
