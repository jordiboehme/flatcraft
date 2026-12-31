//! The app shell: app bar, workspace switcher, Home and toasts. The state and
//! the drawing do not depend on eframe, so tests drive [`shell`] directly.

pub mod about;
pub mod app_bar;
pub mod arrange;
pub mod attention;
pub mod auto_group;
pub mod autosave;
pub mod blade_question;
pub mod bridge_preview;
pub mod bridge_tool;
pub mod calc;
pub mod canvas;
pub mod canvas_snap;
pub mod card_row;
pub mod clipboard;
pub mod collapse;
pub mod context_menu;
pub(crate) mod covered;
pub mod cut;
pub mod cut_bar;
pub mod cutview;
pub mod debug;
pub mod devices;
pub mod dialog;
pub mod earlier;
pub mod export_dialog;
pub(crate) mod file_looks;
pub mod files;
pub mod fit;
pub mod fonts;
pub mod frame;
pub mod group_saving;
pub mod groups;
pub mod handwriting;
pub mod help;
pub mod home;
pub mod icons;
pub mod import_ask;
pub mod import_dialog;
pub mod inside;
pub mod inspector;
pub mod job_picture;
pub mod jobs;
pub mod journal;
pub mod keep_pick;
pub mod kept;
pub mod left_out;
pub mod line_style;
pub(crate) mod lines;
pub mod long;
pub mod machines;
pub mod machines_notice;
pub mod machines_panel;
pub mod manage_machines;
pub mod materials;
pub mod materials_window;
#[cfg(target_os = "macos")]
pub mod menu;
pub mod menu_model;
pub mod metrics;
pub mod number_box;
pub mod objects;
pub mod offset_card;
pub mod offset_preview;
pub mod outcome;
pub mod panel;
pub mod picks;
pub mod prepare;
pub mod profiles_window;
pub mod put_on_list;
pub mod rails;
pub mod rated_step;
pub mod recall;
pub mod recipes;
pub mod report;
pub mod ribbon;
pub mod rng;
pub mod samples;
pub mod save_file;
pub mod save_offer;
pub mod sends;
pub mod settings;
pub mod settings_handwriting;
pub mod settings_window;
pub mod shape_preview;
pub mod shape_tool;
pub mod simulate;
pub mod start_check;
pub mod stencil_check;
pub mod step_tool;
pub mod switcher;
pub mod sysclip;
pub mod text_edit;
pub mod theme;
pub mod timeline;
pub mod toasts;
pub mod tools;
pub mod troubleshoot;

use flatcraft_engine::commands::group::ReorderTo;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use flatcraft_engine::prefs::Theme;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::test_project::{self, MatTest, TestRoom};
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use icons::Icon;
use theme::Tokens;
pub use toasts::Toast;

/// The toast of Undo with nothing to undo.
pub const NOTHING_TO_UNDO: &str = "Great Scott! Nothing to undo.";

/// The toast of Redo with nothing to redo.
pub const NOTHING_TO_REDO: &str = "No fate. Nothing to redo.";

/// The toast of about one successful send in [`PUNCH_IT_ODDS`].
pub const PUNCH_IT: &str = "Punch it.";
pub const PUNCH_IT_ODDS: usize = 5;

/// A command for a document that is no longer the active one changes
/// nothing, and says so.
const OTHER_DOC_ACTIVE: &str = "Another document became active, so nothing was changed.";

/// The toast of a send queued behind another job of its machine.
pub const QUEUED: &str = "Queued. The job waits its turn on its machine.";

/// The toast of a send to the simulator once its playback reached the end:
/// nothing was written or cut.
pub const SIMULATED: &str = "Holodeck cut complete. No real material was harmed.";

/// The toast for a step of a simulated job that has nothing to play: step
/// `n` (1-based) could not be simulated at the click, for the reason
/// `why`. The step itself ran.
pub fn sim_skipped_text(n: usize, why: &str) -> String {
    format!("Step {n} could not be simulated: {why}")
}

/// True for a job sent to the Simulator whose steps play one by one in
/// Simulate (see `FlatCraftApp::pump_sim_jobs`).
fn simulated(job: &flatcraft_engine::jobs::FrozenJob) -> bool {
    job.steps
        .iter()
        .any(|st| st.sim.is_some() || st.sim_error.is_some())
}

/// True for a job of one step sent to the Simulator: it played at the
/// send, and the window keeps the run of its reply
/// (`app.ui.jobs.sent_runs`).
fn one_step_sim(job: &flatcraft_engine::jobs::FrozenJob) -> bool {
    job.steps.len() == 1
        && matches!(
            job.steps[0].payload,
            flatcraft_engine::jobs::Payload::Simulate(_)
        )
        && !simulated(job)
}

/// True for a job that did not reach its end: stopped, failed or
/// cancelled.
fn ended_early(state: &flatcraft_engine::jobs::state::JobState) -> bool {
    use flatcraft_engine::jobs::state::JobState;
    matches!(
        state,
        JobState::Stopped
            | JobState::CancelledAtPlotter
            | JobState::Failed(_)
            | JobState::Cancelled
    )
}

/// How long an agent's send to the simulator waits for its job to show
/// on the runner (the job is queued right after the send is noted).
const AGENT_SIM_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// An agent's send to the simulator of the document `doc_id`, with the
/// run it played when that is still the document's (`None` after an edit),
/// waiting for its job since `at`.
#[derive(Debug, Clone)]
struct AgentSim {
    doc_id: u64,
    run: Option<std::sync::Arc<flatcraft_engine::simulate::SimRun>>,
    at: Instant,
}

/// The stored simulation of the document `doc_id` while it is still valid
/// (as [`flatcraft_engine::session::Session::last_sim`] for any tab).
fn valid_sim(
    s: &flatcraft_engine::session::Session,
    doc_id: u64,
) -> Option<std::sync::Arc<flatcraft_engine::simulate::SimRun>> {
    let d = &s.docs[s.doc_index(doc_id).ok()?];
    d.stored_sim()
        .filter(|r| {
            r.key.doc_id == doc_id
                && r.key.doc_revision == d.revision()
                && r.key.profiles_revision == s.profiles.revision()
                && r.key.materials_revision == s.materials_revision()
                && r.key.roll_gap == s.prefs.roll_start_gap().to_bits()
                && r.key.goes == s.goes_to(doc_id)
        })
        .cloned()
}

/// [`SIMULATED`] for a send that finished while another tab was active.
pub fn simulated_in(name: &str) -> String {
    format!("Holodeck cut of {name} complete. No real material was harmed.")
}

/// File extension of FlatCraft projects.
pub const PROJECT_EXTENSION: &str = "flatcraft";

/// How many recent projects are kept. Home shows the newest
/// [`home::SHOWN_RECENT`] and the rest under "Show all".
pub const MAX_RECENT: usize = 24;

/// How many recent projects the macOS menu's Open Recent lists.
pub const MENU_RECENT: usize = 10;

/// An agent call this recent counts as a connected agent.
pub const AGENT_ACTIVE: Duration = Duration::from_secs(60);

/// The agent pill: an agent called within [`AGENT_ACTIVE`].
pub const AGENT_CONNECTED: &str = "Agent connected";
/// The agent pill: the agent is connected but quiet.
pub const AGENT_IDLE: &str = "Agent idle";
/// The agent pill: the agent's connection closed.
pub const AGENT_DISCONNECTED: &str = "Agent disconnected";
/// The notice when the agent's connection closed.
pub const AGENT_GONE: &str = "The agent disconnected. The window stays open and your work is all here. Save it before you close the window.";

/// The hover card of the agent pill, for its label.
pub fn agent_card(status: &str) -> &'static str {
    match status {
        AGENT_CONNECTED => {
            "An AI agent is working in this window. It cannot start a plotter on its own unless you allow it in Settings.\nIt is connected through MCP (the Model Context Protocol, how agents use apps) and did something in the last minute."
        }
        AGENT_DISCONNECTED => {
            "The agent's connection closed, so it cannot do anything here any more. Keep working, save, and close the window when you are done.\nStart the agent again to connect a new one."
        }
        _ => {
            "An AI agent is connected, but idle right now. It cannot start a plotter on its own unless you allow it in Settings.\nIt uses MCP (the Model Context Protocol, how agents use apps), and it did nothing in the last minute."
        }
    }
}

/// What a send to a file machine does about the save area first
/// ([`FlatCraftApp::save_first`]).
enum SaveFirst {
    /// No area, Don't save or an unticked box: it sends as it is.
    No,
    /// Nothing goes now: the area was not seen, or it holds Send back.
    Held,
    /// Saves to this target, then sends.
    Save(flatcraft_engine::save_offer::SaveTarget),
}

/// The places of the app, each a row of [`frame::WORKSPACES`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Workspace {
    #[default]
    Home,
    Layout,
    Prepare,
    /// Every job: what runs now, what waits next and what ran lately.
    Jobs,
    /// Every job ever sent, and how it went.
    Journal,
    /// Every material with its best settings for one of the machines.
    Materials,
    /// The person's machines: the list, and what each one is.
    Machines,
}

impl Workspace {
    pub fn name(self) -> &'static str {
        frame::row(self).name
    }

    pub fn icon(self) -> Icon {
        frame::row(self).icon
    }

    /// Whether this workspace shows the open document. The one question
    /// every action on the document asks before it runs: Undo, Redo
    /// and Export.
    pub fn shows_document(self) -> bool {
        frame::row(self).document
    }

    /// Why an action on the document is dimmed here: `home` on Home,
    /// `elsewhere` in another workspace that does not show it,
    /// `None` where it shows.
    pub fn away_why(self, home: &'static str, elsewhere: &'static str) -> Option<&'static str> {
        if self.shows_document() {
            None
        } else if self == Workspace::Home {
            Some(home)
        } else {
            Some(elsewhere)
        }
    }

    /// The text a recent project's last workspace is stored as. Only one
    /// that shows the document is ever stored.
    pub fn saved_key(self) -> Option<&'static str> {
        use flatcraft_engine::prefs::{RECENT_LAYOUT, RECENT_PREPARE};
        match self {
            Workspace::Home
            | Workspace::Jobs
            | Workspace::Journal
            | Workspace::Materials
            | Workspace::Machines => None,
            Workspace::Layout => Some(RECENT_LAYOUT),
            Workspace::Prepare => Some(RECENT_PREPARE),
        }
    }

    /// Reads a stored workspace. Files from 0.1.0 to 0.3.x hold "Prepare"
    /// (now Layout) or "Cut" (now Prepare); new files hold the keys of
    /// [`Workspace::saved_key`], so it never gives another workspace.
    pub fn from_saved(text: &str) -> Option<Workspace> {
        use flatcraft_engine::prefs::{RECENT_LAYOUT, RECENT_PREPARE};
        match text {
            "Prepare" | RECENT_LAYOUT => Some(Workspace::Layout),
            "Cut" | RECENT_PREPARE => Some(Workspace::Prepare),
            _ => None,
        }
    }

    pub fn accent(self, t: &Tokens) -> egui::Color32 {
        (frame::row(self).accent)(t)
    }

    /// The workspace's colour for text and thin lines: its ink.
    pub fn ink(self, t: &Tokens) -> egui::Color32 {
        (frame::row(self).ink)(t)
    }
}

/// Everything the window shows that is not part of the engine session.
#[derive(Debug, Default)]
pub struct UiState {
    pub workspace: Workspace,
    /// The last of Home, Layout and Prepare the person was in: what
    /// Materials works on, and where its Back button leads.
    pub place: Workspace,
    /// The materials whose test cut card folds once their send went
    /// through (`sent`); each send carries its own material.
    sent_materials: Vec<String>,
    pub toasts: Vec<Toast>,
    pub show_debug: bool,
    /// The Settings window is open.
    pub show_settings: bool,
    pub profiles: profiles_window::ProfilesState,
    pub settings: settings_window::SettingsState,
    /// The samples of the hands, for every list of them.
    pub hand_samples: settings_handwriting::Samples,
    pub prepare: prepare::PrepareState,
    /// The number of each untitled document's name, by stable document id,
    /// so "Untitled 3" keeps its name when "Untitled 2" closes.
    pub untitled: BTreeMap<u64, usize>,
    /// The open Trace dialog.
    pub trace: Option<import_dialog::TraceDialog>,
    /// What an import asks before it begins.
    pub import_ask: import_ask::ImportAsks,
    pub cut: cut::CutState,
    pub debug: debug::DebugState,
    /// The open unsaved-changes dialog.
    pub unsaved: Option<Unsaved>,
    /// The open Export dialog.
    pub export: Option<export_dialog::ExportDialog>,
    /// The person chose to quit (nothing unsaved, saved or discarded): the
    /// window closes and is not asked again.
    pub closing: bool,
    /// "Quit anyway" stopped the jobs: the window closes once the running
    /// steps stopped, or at this moment at the latest.
    pub quit_after_stop: Option<Instant>,
    /// The jobs "Quit FlatCraft?" watches: every job that was active while
    /// it was open.
    pub quit_jobs: Vec<flatcraft_engine::jobs::JobId>,
    /// When "Quit FlatCraft?" opened by itself (after another answer), by
    /// the window's clock: it ignores clicks and keys for
    /// [`start_check::QUIET`] from then.
    pub jobs_question_since: Option<Instant>,
    pub about: about::AboutState,
    pub home: home::HomeState,
    /// Home's "Make it again": the recipes, read on a thread of their own.
    pub recipes: recipes::Recipes,
    /// The names of recovered copies that opened without a path (their
    /// original changed, is gone or is open in another tab), by doc id:
    /// the tab reads "<name> (recovered)".
    pub recovered_names: std::collections::HashMap<u64, String>,
    /// Documents "Close other tabs" still has to ask about, after the one
    /// the unsaved-changes dialog asks about now.
    pub close_queue: Vec<u64>,
    /// The open "How did it go?" question about a cut.
    pub outcome: Option<outcome::RatingDialog>,
    /// The "How did it go?" questions of cuts that just ended, oldest
    /// first: each opens once no other dialog is open (one dialog at a
    /// time), one after another.
    pub outcome_next: std::collections::VecDeque<outcome::RatingDialog>,
    /// The start checks before a knife moves: one card per waiting job in
    /// Jobs.
    pub start_check: start_check::StartChecks,
    /// The Machines panel and its indicator.
    pub machines: machines_panel::MachinesPanel,
    /// The Machines workspace.
    pub manage: manage_machines::ManageState,
    /// The jobs and their rows (Now, Next, Recent).
    pub jobs: jobs::JobsState,
    /// The Journal: its table, its filters and its details.
    pub journal: journal::JournalState,
    /// "Place next to earlier cuts": its picker and what it has read.
    pub earlier: earlier::EarlierUi,
    /// The "It didn't cut right..." helper.
    pub troubleshoot: troubleshoot::TroubleshootState,
    /// The Materials workspace.
    pub materials: materials_window::MaterialsWindowState,
}

/// What the unsaved-changes dialog asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsaved {
    /// Quitting while documents have unsaved changes: the dialog asks
    /// about `asking`; `answered` are the documents already answered in
    /// this round, each with its revision right after the answer. Every
    /// document with unsaved changes that is not answered yet follows in
    /// turn, also one that became unsaved during the round, and one that
    /// changed again after its answer (its revision moved).
    Quit {
        asking: u64,
        answered: Vec<(u64, u64)>,
    },
    /// Closing this document with unsaved changes.
    Close(u64),
    /// Closing this document, which is saved, with words for handwriting
    /// that are not written yet.
    CloseWords(u64),
    /// Quitting with such words in documents that nothing else asked
    /// about, with the ones this Quit round answered already.
    QuitWords { answered: Vec<(u64, u64)> },
    /// Quitting while a long command of the window (an import, a trace,
    /// an export) still runs, with the documents this Quit round answered
    /// already (as in `Quit`).
    Busy { answered: Vec<(u64, u64)> },
    /// Quitting while jobs are not finished (preparing, queued, waiting,
    /// running or paused), with the documents this Quit round answered
    /// already (as in `Quit`).
    Jobs { answered: Vec<(u64, u64)> },
}

/// The answer in the unsaved-changes dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsavedChoice {
    /// Save (asks for a path for an untitled document), then go on.
    Save,
    /// Go on and lose the changes.
    Discard,
    /// Stay as it is.
    Cancel,
}

impl UiState {
    /// The name of a document without a path: "<name> (recovered)" for a
    /// recovered copy, else "Untitled N".
    pub fn untitled_name(&self, doc_id: u64) -> String {
        if let Some(name) = self.recovered_names.get(&doc_id) {
            return format!("{name} (recovered)");
        }
        let n = self.untitled.get(&doc_id).copied().unwrap_or(1);
        format!("Untitled {n}")
    }

    /// Numbers documents seen for the first time and forgets closed ones.
    pub fn number_documents(&mut self, open: &[u64]) {
        self.recovered_names.retain(|id, _| open.contains(id));
        self.untitled.retain(|id, _| open.contains(id));
        for id in open {
            if !self.untitled.contains_key(id) {
                let next = self.untitled.values().max().map_or(1, |n| n + 1);
                self.untitled.insert(*id, next);
            }
        }
    }
}

/// Something the person asked for this frame. The widgets only collect
/// actions; [`FlatCraftApp::apply`] runs them after drawing, so the session
/// lock is never held while a widget draws.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Open or fold the docked Machines panel (the indicator in the app
    /// bar).
    ToggleMachines,
    /// Go to what waits for the person (the indicator while something
    /// does).
    ShowWaiting,
    /// Cut or Copy of `ids` in the document `doc_id` (`object.cut` or
    /// `object.copy`), which also gives other apps the objects through the
    /// system clipboard once the command worked.
    CopyOut {
        doc_id: u64,
        ids: Vec<u64>,
        cut: bool,
    },
    /// A Paste: the clipboard worker reads the system clipboard, and the
    /// window pastes what it found when the answer comes
    /// ([`FlatCraftApp::pump_clipboard`]).
    PasteFromClipboard(sysclip::PasteRequest),
    /// What the box under Material asks for ([`earlier::rows`]).
    Earlier(earlier::Ask),
    /// Write by hand what the Handwriting section asks for, on the worker and
    /// as one undo step.
    WriteByHand {
        doc_id: u64,
        asks: Vec<flatcraft_engine::handwriting::Ask>,
    },
    /// Stop the handwriting the window writes.
    StopWriting,
    /// Stop the handwriting an agent writes.
    StopAgentWriting,
    /// A registry command, as `Origin::User`, on the document it was made
    /// for. If another document became active meanwhile (an agent opened
    /// one), it is not run.
    Run {
        doc_id: u64,
        command: &'static str,
        params: Value,
    },
    /// "Keep for this pen": the speed and force of the pen step `step`
    /// become those of its pen ([`Session::keep_for_pen`]).
    KeepForPen {
        doc_id: u64,
        step: u32,
    },
    /// What the person answered to "Which blade is in your ...?"
    /// ([`blade_question::Answer`]).
    Blade {
        machine: flatcraft_engine::machines::MachineId,
        answer: blade_question::Answer,
    },
    /// "Add step" in the Objects panel: `steps.add` after the step `after`,
    /// then `steps.show` makes the new step active, so new objects go
    /// into it. An agent's `steps.add` leaves the active step alone.
    AddStep {
        doc_id: u64,
        after: u32,
    },
    /// "New step" of the Step submenu: `steps.add` after the step
    /// `after` with the objects `ids` moved or projected into it, in one
    /// undo step, then `steps.show` makes it active. The ids are taken at the click: making the step active can
    /// change the selection.
    NewStepWith {
        doc_id: u64,
        after: u32,
        ids: Vec<u64>,
        project: bool,
    },
    /// "New step..." of Move lines to step: `shape.move_to_step` with a
    /// new step for the lines `shapes` of object `id`, in one undo step,
    /// then `steps.show` makes the new step active. An agent's move leaves
    /// the active step alone.
    MoveLinesToNewStep {
        doc_id: u64,
        id: u64,
        shapes: Vec<flatcraft_core::shapes::ShapeRef>,
    },
    /// A registry command, as `Origin::User`, in the document it was made
    /// for even when another one became active meanwhile: a value typed
    /// into a Position and size field, which applies when the field is
    /// left (see `ribbon::finish_pending`).
    RunIn {
        doc_id: u64,
        command: &'static str,
        params: Value,
    },
    /// Store the "Each object" switch of the Transform group in the
    /// preferences, so the next start has it as it was.
    RememberEach(bool),
    /// Store the "Material colours" switch of Layout and Prepare in the
    /// preferences, so the next start has it as it was.
    RememberMaterialColours(bool),
    /// Store the ribbon's Snap switch and its targets in the preferences
    /// (`Preferences::snap`; the snap distance stays as it is).
    RememberSnap(flatcraft_engine::prefs::SnapPrefs),
    /// Store what the person chose for the side panels (Objects, Object
    /// and Job, Plan, Machines, Jobs, Details) in the preferences.
    RememberPanels([flatcraft_engine::prefs::PanelUser; rails::PANEL_COUNT]),
    /// Store the side panel sections opened or folded since the last time
    /// (merged into `Preferences::panel_sections`).
    RememberSections(std::collections::BTreeMap<String, bool>),
    /// Store tips the person hid (added to `Preferences::hidden_tips`).
    HideTips(std::collections::BTreeSet<String>),
    /// The X of a hint about the design: hide it in document `doc_id`.
    HideHint {
        doc_id: u64,
        hint: inspector::hide::HintRef,
        note: &'static str,
    },
    /// "Show again": every hint hidden in document `doc_id`.
    ShowHiddenHints {
        doc_id: u64,
    },
    /// Store the values a tool card ran with in the preferences
    /// (`Preferences::tool_cards`), for the next card and the one-click
    /// Arrange once.
    RememberCards(inspector::tool_card::Values),
    /// Pin a ribbon action, or unpin it, in the preferences
    /// (`ribbon_pins`, by [`tools::Tool::id`]).
    SetPin {
        id: &'static str,
        pinned: bool,
    },
    /// Select these objects and move the Layout view to them (an
    /// issue's "Show me").
    ShowMe {
        doc_id: u64,
        ids: Vec<u64>,
    },
    /// Select these objects and open the Auto bridges card on them (an
    /// issue's "Auto bridges...").
    OpenAutoBridges {
        doc_id: u64,
        ids: Vec<u64>,
    },
    /// Ask for a file and import it into this document.
    Import {
        doc_id: u64,
    },
    /// Go inside this object of this document with the shape at this
    /// point on the mat picked (a line within `reach_mm`, else a fill).
    GoInside {
        doc_id: u64,
        id: u64,
        at_mm: kurbo::Point,
        reach_mm: f64,
    },
    /// Open the Trace dialog for this raster object.
    TraceDialog {
        doc_id: u64,
        id: u64,
    },
    /// Files dropped on the window: projects open, SVGs, PDFs and images are
    /// imported into the active document, one `object.import` each.
    Dropped(Vec<PathBuf>),
    /// Ask where an object's linked file went, then `object.relink`.
    Reconnect {
        doc_id: u64,
        id: u64,
    },
    /// Relink these objects to these files (`also_found` of a relink).
    ReconnectAll {
        doc_id: u64,
        items: Vec<(u64, PathBuf)>,
    },
    /// Check the linked files of the active document soon.
    CheckSources,
    /// Save this document; asks for a path if it has none.
    Save {
        doc_id: u64,
    },
    /// Ask for a path, then save this document there.
    SaveAs {
        doc_id: u64,
    },
    /// Save this document to this path.
    SaveTo {
        doc_id: u64,
        path: PathBuf,
    },
    /// Open the Export dialog for this document, on the selection when
    /// there is one.
    ExportDialog {
        doc_id: u64,
    },
    /// Ask where to save, then export as the dialog says
    /// (`document.export`, as the person).
    Export(export_dialog::ExportDialog),
    /// Ask for a project file and open it.
    OpenDialog,
    /// Open this project file.
    Open(PathBuf),
    /// Home: take this project off the recent list (and its picture).
    /// Only the window does this; no registry command changes the list.
    RemoveRecent(PathBuf),
    /// Home: ask where a recent project that moved went, open it there and
    /// put it in the old one's place.
    LocateRecent(PathBuf),
    /// Home: open the bundled file with this id ([`samples::File`]) as a new
    /// untitled document.
    OpenSample(&'static str),
    /// Home: switch to the open document with this id, in this workspace.
    ShowOpen(u64, Workspace),
    /// Home: open the recovered copy with this index in
    /// [`home::HomeState::recovered`] in a tab, with its changes unsaved.
    OpenRecovered(usize),
    /// Home: ask before throwing away the recovered copy with this index.
    DiscardRecovered(usize),
    /// The answer "Throw it away": throws away the copy the question was
    /// asked about ([`home::HomeState::discard`], kept when it was asked,
    /// so a list read again meanwhile never changes which one).
    DiscardRecoveredConfirmed,
    /// The "+" tab: always a new document.
    NewDocument,
    /// Home's New and Cmd+N: reuse the active document if it is pristine,
    /// else open a new one; then go to Layout.
    NewProject,
    /// A card of Home's New row: the existing New, Import, Open or Test
    /// patterns action, on a new project where it needs one.
    StartWith(home::Start),
    /// Home's Test patterns card: a new project with a Quick check test
    /// pattern across the whole cutting width.
    TestPatterns,
    /// Make this document the active one.
    Switch(u64),
    /// Close this document.
    Close(u64),
    /// Undo the last change of this document.
    Undo(u64),
    /// Redo the last undone change of this document.
    Redo(u64),
    SetWorkspace(Workspace),
    /// Show the Prepare workspace's simulation view: the Compare strategies
    /// link, the quality check's "Show in Simulator" and a send to the
    /// simulator that landed.
    ShowSimulation,
    /// Open this plotter in Machines, in the presets (the reading guide
    /// of a test sheet, for the blade offset, the scale and the mirror).
    EditPlotter(String),
    /// Go to Machines with this blade of this machine open at its offset.
    ShowBlade {
        machine: flatcraft_engine::machines::MachineId,
        tool: String,
    },
    /// Send this document's job (`job.send`, as the person) to the
    /// plotter `plotter_id`, the one the button or the menu item named.
    /// When the document's plotter is another one by then (an agent
    /// switched it), nothing is sent.
    Send {
        doc_id: u64,
        plotter_id: String,
    },
    /// Send selected only: a one-off send of the objects `ids` of this
    /// document to the plotter `plotter_id` (`job.send` with `ids`).
    /// Skip stays as it is; a test pattern in it is left out of
    /// the next full send once it is done.
    SendSelected {
        doc_id: u64,
        plotter_id: String,
        ids: Vec<u64>,
    },
    /// "Save as file..." of this document's job for the plotter `plotter_id`
    /// (`None`: the one it has, as the command search asks).
    SaveFile {
        doc_id: u64,
        plotter_id: Option<String>,
    },
    /// "Put on the cut list": a copy of this document as it is now, or of
    /// `only` these objects, goes on the cut list. Sends nothing.
    PutOnCutList {
        doc_id: u64,
        only: Option<Vec<u64>>,
    },
    /// "Use those": puts the values of the last good cut (`params`, a
    /// `steps.apply`) back on the document `doc_id` as one undo step, and
    /// with `job` (a job waiting at its start check) sends the document
    /// again to that job's machine and cancels `job` once the new one is
    /// queued ([`FlatCraftApp::use_last_good`]).
    UseLastGood {
        job: Option<flatcraft_engine::jobs::JobId>,
        doc_id: u64,
        params: Value,
    },
    /// "Make it again" of a recipe (Home, the Journal): its file's tab
    /// becomes active, or the file opens, and the job's settings go on it
    /// as one undo step ([`FlatCraftApp::make_again`]).
    MakeAgain(Box<flatcraft_engine::cutlog::CutEntry>),
    /// Put it back: the tests of this document that were cut on their own
    /// go back into the next full send (`job.put_back`).
    PutBack {
        doc_id: u64,
    },
    /// Cut the test: the peel test on the mat of this document, cut on
    /// its own ([`FlatCraftApp::cut_the_test`]).
    CutTheTest {
        doc_id: u64,
    },
    /// A force ladder on the mat of this document
    /// ([`FlatCraftApp::cut_the_ladder`]).
    CutTheLadder {
        doc_id: u64,
        test: MatTest,
    },
    /// A test the mat of this document has no room for, in a new project
    /// ([`FlatCraftApp::test_in_new_project`]).
    TestInNewProject {
        doc_id: u64,
        test: MatTest,
    },
    /// The Prepare bar's Add: adds a machine of the plotter preset `preset_id`
    /// (`Machines::add`), saves it and picks it for the document `doc_id`.
    AddMachine {
        doc_id: u64,
        preset_id: String,
    },
    /// A pick in the Machine list (the Prepare bar or Layout's Job card):
    /// your machine `machine` (or a simulator, `None`) becomes where the
    /// job of document `doc_id` goes, and the document takes its plotter
    /// preset `plotter_id`.
    PickMachine {
        doc_id: u64,
        machine: Option<flatcraft_engine::machines::MachineId>,
        plotter_id: String,
    },
    /// A preset of a machine in the Machine list: your machine `machine`
    /// uses `preset` from now on, in every design
    /// ([`FlatCraftApp::use_preset`]), and becomes where the job of document
    /// `doc_id` goes.
    PickPreset {
        doc_id: u64,
        machine: flatcraft_engine::machines::MachineId,
        preset: String,
    },
    /// Where the roll of this machine comes from, from the menu of the start
    /// of the roll ([`FlatCraftApp::turn_roll`]).
    TurnRoll(
        flatcraft_engine::machines::MachineId,
        flatcraft_engine::start::RollFrom,
    ),
    /// The Send key: sends the job of document `doc_id` like the Send
    /// button, only in Prepare and only when the button could be pressed;
    /// otherwise a notice says why.
    SendKey(u64),
    /// Show this file in the file manager.
    Reveal(PathBuf),
    /// Copy this path to the clipboard.
    CopyPath(PathBuf),
    /// Ask "How did it go?" about this cut of the cut log.
    AskOutcome(String),
    /// Open the "It didn't cut right..." helper (Prepare workspace, Help
    /// menu). From Home it goes to Prepare first.
    Troubleshoot,
    /// Open that helper for the step that made the run `index` of the cut
    /// `entry`, in its own design ([`rated_step::find`]). `loaded` is the
    /// Journal's copy of the entry, for one the log does not hold.
    TroubleshootRated {
        entry: String,
        index: u32,
        loaded: Option<Box<flatcraft_engine::cutlog::CutEntry>>,
    },
    /// Record the person's answers about a cut in the cut log: the two
    /// questions of each blade step (`blocks`), the rated squares of each
    /// force ladder (`(first run, squares)`), the note and whether a new
    /// blade went in. Not a command: only the person rates. `loaded` is
    /// the Journal's copy of the entry, which is rated from it (an entry
    /// only in an archive too); `None`: the cut log has it.
    RecordOutcome {
        entry: String,
        blocks: Vec<flatcraft_engine::materials::StepAnswer>,
        ladders: Vec<outcome::LadderAnswers>,
        note: String,
        new_blade: bool,
        loaded: Option<Box<flatcraft_engine::cutlog::CutEntry>>,
    },
    /// Show this error as a toast.
    Error(String),
    /// Show this note as an info toast.
    Notice(&'static str),
    /// Show this text as an info toast.
    Info(String),
    /// Close every document but this one; each one with unsaved changes
    /// asks first, one after the other.
    CloseOthers(u64),
    /// Ask for a capture fixture and show it in the Debug panel.
    OpenCapture,
    /// Save the rows the shown Debug tab shows to a file in this format
    /// (the tab's Export... menu).
    ExportDebug(flatcraft_engine::debug_export::ExportFormat),
    /// Ask where to save a debug report and write it there (the Debug
    /// window's Save debug report...), with the design file and the
    /// serial numbers when their boxes are ticked.
    SaveDebugReport {
        include_design: bool,
        include_serials: bool,
    },
    /// Open the Settings window (Settings button, Settings menu item, Cmd+,).
    ShowSettings,
    /// Open Manage machines (the Machines row in Settings).
    ManageMachines,
    /// Go to Materials (Window menu, Cmd+Shift+M, a picker's
    /// "Browse materials...", the Job card, Settings, the troubleshooter),
    /// with `select` picked when given.
    OpenMaterials {
        select: Option<String>,
    },
    /// Home's "All recipes (n)": goes to the Journal and lists only the
    /// recipes.
    ShowRecipes,
    /// "Save as my setting" on the Job card: `values` become the person's
    /// setting for `material` (named `name`) on `machine`. Not a command:
    /// agents cannot make a setting.
    SaveSetting {
        material: String,
        name: String,
        machine: flatcraft_engine::machines::MachineId,
        /// The blade of the step, by the id its cuts have.
        blade: Option<String>,
        values: flatcraft_engine::materials::CutValues,
        /// The person typed the step's force (see
        /// [`flatcraft_engine::materials::SaveFrom`]).
        force_typed: bool,
    },
    /// A preset save or delete, or a folder pick, from the Settings window.
    Profiles(profiles_window::Request),
    /// Open the About dialog (Help menu, macOS app menu).
    ShowAbout,
    /// Open the Shortcuts page of Settings.
    ShowShortcuts,
    /// Open Settings on the page Handwriting, to add a hand.
    ShowHands,
    /// Open a link in the browser.
    OpenUrl(String),
    /// Pick files for the Handwriting page of Settings.
    PickHandwritingModel,
    /// A macOS menu item that needs the snapshot or the keyboard focus.
    Menu(menu_model::Cmd),
    /// Quit; asks first when a document has unsaved changes.
    Quit,
    /// The answer in the unsaved-changes dialog, with the question it
    /// answers: an answer to a question no longer asked is ignored.
    Unsaved(Unsaved, UnsavedChoice),
}

impl Action {
    /// Whether the action saves, closes or quits, so a value still typed
    /// into a field must count first.
    fn needs_typed_values(&self) -> bool {
        matches!(
            self,
            Action::Save { .. }
                | Action::SaveAs { .. }
                | Action::ExportDialog { .. }
                | Action::SaveTo { .. }
                | Action::Close(_)
                | Action::CloseOthers(_)
                | Action::Quit
        )
    }

    /// A registry command on the document `doc_id`.
    pub fn run(doc_id: u64, command: &'static str, params: Value) -> Self {
        Action::Run {
            doc_id,
            command,
            params,
        }
    }
}

/// Where a force ladder went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LadderIn {
    Document,
    /// Beside the design, which has no room.
    NewProject,
    /// A project started on Home.
    Home,
}

/// A monotonic clock.
pub type Clock = std::sync::Arc<dyn Fn() -> Instant + Send + Sync>;

/// The FlatCraft window.
pub struct FlatCraftApp {
    pub session: SharedSession,
    pub config_dir: PathBuf,
    pub ui: UiState,
    pub tokens: Tokens,
    /// egui's own theme preference is System (the preference is System).
    pub follows_system: bool,
    /// True for a window started by `flatcraft mcp --window`.
    pub agent: bool,
    /// The notice that the agent disconnected was shown.
    agent_gone_told: bool,
    /// File dialogs; tests replace them.
    pub files: Box<dyn files::FilePicker>,
    /// Traces the Trace dialog's previews; tests replace it.
    pub tracer: import_dialog::Tracer,
    /// Shows sent files in the file manager; tests replace it.
    pub revealer: Box<dyn files::Revealer>,
    /// `Preferences.hidden_tips` as this window last followed it.
    tips_seen: std::collections::BTreeSet<String>,
    /// The distance between objects of the settings that the cards follow.
    distance_seen: f64,
    /// The notice about the machines file, if one was shown.
    machines_notice: Option<machines_notice::Shown>,
    /// The monotonic clock that the quiet moments of dialogs, toasts, the source-check
    /// debounce and arrow-key bursts go by; tests replace it.
    pub clock: Clock,
    /// The window title and the attention request of waiting jobs.
    pub attention: attention::Attention,
    /// The notices of waits and of sends up next, that lead to Jobs.
    pub(crate) notices: attention::Notices,
    /// The window has the focus, as the last `WindowFocused` event said
    /// (true until one says otherwise). eframe's `ViewportInfo::focused`
    /// wins when it is filled.
    pub focused: bool,
    /// Runs a check of linked files on a worker thread; tests replace it.
    pub source_check: flatcraft_mcp::server::SourceChecker,
    /// The check of linked files that is running, if any.
    pub source_check_job: Option<std::sync::mpsc::Receiver<prepare::CheckDone>>,
    /// The window's long commands (import, trace, reload, relink, open,
    /// export), run off the session lock on a worker, one at a time.
    pub long: long::LongJobs,
    /// The save of a design before its job starts or its send is queued
    /// (the save offer), on a worker of its own, one at a time.
    pub saver: save_offer::Saver,
    /// Why something cannot go on the cut list, for the menus.
    pub(crate) list_check: std::sync::Arc<put_on_list::ListCheck>,
    /// "Save as file...": the job being made and written.
    pub file_save: save_file::FileSave,
    /// The sends the job runner still prepares, waiting for their reply.
    pub sends: sends::Sends,
    /// The count of the newest send to the simulator the window has seen
    /// (`Session::last_simulator_send`): a higher one is new.
    simulator_sends_seen: u64,
    /// An agent's sends to the simulator whose job the runner does not
    /// list yet (see [`FlatCraftApp::pump_simulator_sends`]).
    agent_sims: Vec<AgentSim>,
    /// The person's Documents folder, where the folder picker of a
    /// machine without a folder starts. Handed in by `main`
    /// ([`Self::with_documents_dir`]); `None` lets the system choose.
    pub documents_dir: Option<PathBuf>,
    /// The wait budget of the frame being drawn (see
    /// [`FlatCraftApp::frame_deadline`]); `None` between frames.
    pub frame_deadline: Option<Instant>,
    /// Rolls the maker quote and the rare "Punch it." toast. Seeded with
    /// [`rng::DEFAULT_SEED`]; `main` seeds it from the clock and tests with
    /// [`FlatCraftApp::with_seed`].
    pub rng: rng::XorShift,
    /// Key events the macOS menu bar passes on to the focused widget. It
    /// owns the Cmd keys, so a click on Undo, Select All and the like
    /// hands the key to the text field itself. They enter the next frame.
    pub injected: Vec<egui::Event>,
    /// The app bar is the window's title bar (macOS, see
    /// [`app_bar::viewport`]): it leaves room for the traffic lights and
    /// moves the window. Tests turn it on with [`Self::with_title_bar`].
    pub title_bar: bool,
    /// What a double-click on the title bar does; `None`: the system's
    /// setting. Tests set it with [`Self::with_double_click`].
    pub double_click: Option<app_bar::DoubleClick>,
    /// The wall clock Home's "2 hours ago" and the recent list go by;
    /// tests replace it.
    pub wall_clock: std::sync::Arc<dyn Fn() -> std::time::SystemTime + Send + Sync>,
    /// Draws the picture of a project file for Home (on a worker thread);
    /// tests replace it.
    pub thumbnailer: home::Thumbnailer,
    /// Home draws its pictures within the frame instead of on a worker
    /// thread. Tests turn it on, so no worker wakes the window at a random
    /// frame; see [`Self::with_inline_pictures`].
    pub inline_pictures: bool,
    /// Whether the system asks for reduced motion (the toasts then draw
    /// no countdown ring); tests replace it.
    pub reduce_motion: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
    /// Keeps the computer awake while a knife moves; `main` gives it the
    /// platform's hold ([`Self::with_awake`]), tests a fake.
    pub awake: crate::awake::KeepAwake,
    /// What a quit from the system (the Dock, a logout, a shutdown) reads
    /// to know whether the window asks first; `main` gives it
    /// [`crate::os_quit::SYSTEM`] (see [`Self::pump_os_quit`]).
    pub os_quit: Option<&'static crate::os_quit::OsQuit>,
    /// The recovery copies of documents with unsaved changes (see
    /// [`autosave`]); off until [`Self::with_recovery`].
    pub autosave: autosave::Autosave,
    /// The system clipboard's worker: what Copy and Cut give other apps.
    /// [`sysclip::NoClipboard`] until `main` installs the real one
    /// ([`Self::with_system_clipboard`]).
    /// It also keeps this window's token, which the clipboard marker of
    /// its Copy and Cut carries ([`sysclip::ClipWorker::token`]).
    pub sysclip: sysclip::ClipWorker,
    /// The poll of the plotters on USB (see [`devices`]); off until
    /// [`Self::with_device_polling`].
    pub devices: devices::DevicePoll,
    /// The macOS menu bar; it must live as long as the app.
    #[cfg(target_os = "macos")]
    menu: Option<menu::AppMenu>,
}

/// Deletes the data of jobs Recent does not show any more
/// ([`flatcraft_engine::jobs::stored::sweep`]), on a thread of its own: it
/// reads the whole cut log. Without the thread the next job that ends
/// cleans up.
pub(crate) fn sweep_recent_jobs(config_dir: PathBuf) {
    let spawned = std::thread::Builder::new()
        .name("recent jobs".into())
        .spawn(move || {
            flatcraft_engine::jobs::stored::sweep(&config_dir, std::time::SystemTime::now());
        });
    if let Err(e) = spawned {
        eprintln!("warning: cannot clean up the recent jobs: {e}");
    }
}

impl FlatCraftApp {
    /// Installs the fonts and the theme of the preferences on `ctx`, and
    /// lets go of the data of jobs Recent does not show any more
    /// ([`sweep_recent_jobs`]) and of handwriting models nobody uses.
    pub fn new(ctx: &egui::Context, session: SharedSession, config_dir: PathBuf) -> Self {
        let (
            theme,
            rotate_each,
            colours,
            snapping,
            cards,
            panels,
            sections,
            tips,
            seen,
            distance_seen,
        ) = {
            let s = lock(&session);
            (
                s.prefs.theme,
                s.prefs.rotate_each,
                s.prefs.show_material_colours,
                s.prefs.snap,
                arrange::memory_from_prefs(&s.prefs.tool_cards),
                rails::Panels::from_prefs(&s.prefs),
                s.prefs.panel_sections.clone(),
                s.prefs.hidden_tips.clone(),
                s.last_simulator_send().map_or(0, |n| n.count),
                s.prefs.object_distance(),
            )
        };
        sweep_recent_jobs(config_dir.clone());
        settings_handwriting::sweep(config_dir.clone());
        inspector::blocks::seed(ctx, sections);
        inspector::blocks::seed_tips(ctx, tips.clone());
        let tokens = Tokens::for_theme(theme, ctx.system_theme());
        fonts::install(ctx);
        theme::apply(ctx, &tokens, theme == Theme::System);
        // A tool bar that collapses or expands discards the pass it measured
        // in (see `collapse`): up to two steps in one frame, so the person
        // never sees a half-collapsed bar.
        ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(3).expect("3 > 0"));
        let mut ui = UiState::default();
        ui.prepare.fields.each = rotate_each;
        ui.prepare.show_material_colours = colours;
        ui.prepare.snapping = snapping;
        ui.prepare.panel_last = cards;
        ui.prepare.panels = panels;
        Self {
            sysclip: sysclip::ClipWorker::new(Box::new(sysclip::NoClipboard), ctx.clone())
                .with_token(clip_token()),
            list_check: std::sync::Arc::new(put_on_list::ListCheck::new(session.clone())),
            session,
            config_dir,
            ui,
            tips_seen: tips,
            distance_seen,
            machines_notice: None,
            tokens,
            follows_system: theme == Theme::System,
            agent: false,
            agent_gone_told: false,
            files: Box::new(files::NativePicker),
            tracer: std::sync::Arc::new(flatcraft_import::trace::trace),
            revealer: Box::new(files::NativeRevealer::default()),
            clock: std::sync::Arc::new(Instant::now),
            attention: attention::Attention::default(),
            notices: attention::Notices::default(),
            focused: true,
            source_check: std::sync::Arc::new(flatcraft_engine::commands::sources::check_unlocked),
            source_check_job: None,
            long: long::LongJobs::new(ctx),
            saver: save_offer::Saver::default(),
            file_save: save_file::FileSave::default(),
            sends: sends::Sends::default(),
            simulator_sends_seen: seen,
            agent_sims: Vec::new(),
            documents_dir: None,
            frame_deadline: None,
            rng: rng::XorShift::default(),
            injected: Vec::new(),
            title_bar: cfg!(target_os = "macos"),
            double_click: None,
            reduce_motion: std::sync::Arc::new(toasts::system_reduce_motion),
            wall_clock: std::sync::Arc::new(std::time::SystemTime::now),
            thumbnailer: std::sync::Arc::new(home::render_project),
            inline_pictures: false,
            awake: crate::awake::KeepAwake::default(),
            os_quit: None,
            autosave: autosave::Autosave::default(),
            devices: devices::DevicePoll::default(),
            #[cfg(target_os = "macos")]
            menu: None,
        }
    }

    /// Lists the plotters on USB about every [`devices::POLL_EVERY`], as
    /// `mode` says. Only `main` asks for the worker poll; the tests that
    /// poll list on the frame thread, on a session with a fake finder.
    /// Without it the window never lists USB.
    pub fn with_device_polling(mut self, mode: devices::Polling) -> Self {
        self.devices.mode = mode;
        self
    }

    /// Uses `c` as the system clipboard (`main`: the real one; tests: a
    /// fake). A new worker takes over; the old one ends.
    pub fn with_system_clipboard(mut self, c: impl sysclip::SystemClipboard + 'static) -> Self {
        self.sysclip = self.sysclip.on(Box::new(c));
        self
    }

    /// Replaces the system's title-bar double-click setting.
    pub fn with_double_click(mut self, action: app_bar::DoubleClick) -> Self {
        self.double_click = Some(action);
        self
    }

    /// Reads the wall clock from `f` instead of `SystemTime::now` (tests).
    pub fn with_wall_clock(
        mut self,
        f: impl Fn() -> std::time::SystemTime + Send + Sync + 'static,
    ) -> Self {
        self.wall_clock = std::sync::Arc::new(f);
        self
    }

    /// Draws Home's project pictures with `f` instead of the preview
    /// renderer (tests).
    pub fn with_thumbnailer(
        mut self,
        f: impl Fn(&flatcraft_device::ProfileStore, &Path, [u8; 3]) -> Result<Vec<u8>, String>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.thumbnailer = std::sync::Arc::new(f);
        self
    }

    /// Draws Home's pictures within the frame (`true`) or on a worker
    /// thread (tests).
    pub fn with_inline_pictures(mut self, on: bool) -> Self {
        self.inline_pictures = on;
        self
    }

    /// Writes recovery copies into `instance`, this process's recovery
    /// folder, and reads the copies a crash left behind for Home.
    pub fn with_recovery(
        mut self,
        instance: std::sync::Arc<flatcraft_engine::recovery::Instance>,
    ) -> Self {
        self.autosave.instance = Some(instance);
        home::refresh_recovered(&mut self);
        self
    }

    /// Writes the recovery copies within the frame instead of on a worker
    /// thread (tests), like [`Self::with_inline_pictures`].
    pub fn with_inline_autosave(mut self) -> Self {
        self.autosave.inline = true;
        self
    }

    /// Replaces the system's reduced-motion setting.
    pub fn with_reduce_motion(mut self, f: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.reduce_motion = std::sync::Arc::new(f);
        self
    }

    /// Whether the app bar is the window's title bar (see
    /// [`FlatCraftApp::title_bar`]).
    pub fn with_title_bar(mut self, on: bool) -> Self {
        self.title_bar = on;
        self
    }

    /// Marks a window started by `flatcraft mcp --window`.
    pub fn with_agent(mut self) -> Self {
        self.agent = true;
        self
    }

    /// Traces previews with `f` instead of the real tracer (tests).
    pub fn with_tracer(
        mut self,
        f: impl Fn(
            &[u8],
            &flatcraft_core::document::TraceSettings,
            f64,
        )
            -> Result<flatcraft_import::trace::TraceResult, flatcraft_import::ImportError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.tracer = std::sync::Arc::new(f);
        self
    }

    /// Reveals files with `r` instead of the file manager (tests).
    pub fn with_revealer(mut self, r: impl files::Revealer + 'static) -> Self {
        self.revealer = Box::new(r);
        self
    }

    /// Reads the time from `clock` instead of `Instant::now` (tests).
    /// Also the session's clock, so agent activity is stamped by it and
    /// the agent pill agrees.
    pub fn with_clock(mut self, clock: impl Fn() -> Instant + Send + Sync + 'static) -> Self {
        self.clock = std::sync::Arc::new(clock);
        lock(&self.session).clock = flatcraft_engine::session::AgentClock(self.clock.clone());
        self
    }

    /// Checks linked files with `f` (on the worker thread) instead of
    /// `sources::check_unlocked` (tests).
    pub fn with_source_check(
        mut self,
        f: impl Fn(
            &std::sync::Mutex<Session>,
        ) -> (flatcraft_engine::commands::sources::CheckResult, bool)
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.source_check = std::sync::Arc::new(f);
        self
    }

    /// Holds the computer awake with `platform` while a knife moves
    /// (see [`crate::awake`]). Without it nothing is held.
    pub fn with_awake(mut self, platform: Box<dyn crate::awake::Awake>) -> Self {
        self.awake = crate::awake::KeepAwake::new(platform);
        self
    }

    /// Answers quits from the system from `q` (see [`Self::pump_os_quit`]).
    pub fn with_os_quit(mut self, q: &'static crate::os_quit::OsQuit) -> Self {
        self.os_quit = Some(q);
        self
    }

    /// Each frame: a quit from the system that was refused asks the quit
    /// question now, as the Quit menu item would; and the system learns
    /// whether a quit would ask first (a job not finished, work still
    /// running, unsaved changes, notes that could not be written), and which
    /// typed notes to write before it answers. Never while the window
    /// closes.
    pub fn pump_os_quit(&mut self, ctx: &egui::Context) {
        let Some(q) = self.os_quit else {
            return;
        };
        if q.take_asked() && !self.ui.closing && self.ui.unsaved.is_none() {
            self.apply(ctx, vec![Action::Quit]);
        }
        let ask = !self.ui.closing
            && (self.at_work().is_some()
                || self.unfinished_jobs() > 0
                || !self.dirty_docs().is_empty()
                || !self.docs_with_words(&[]).is_empty()
                || self.file_save.writing()
                || self.notes_hold_a_quit());
        q.set_ask_first(ask);
        q.save_first(self.typed_notes_saver());
    }

    /// Holds the computer awake while a job runs or is paused on a
    /// machine that moves a knife, and lets go when none is left. Runs on
    /// the window's thread in every frame (also while it is hidden); the
    /// platform is called only when that changes.
    pub fn pump_awake(&mut self) {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        self.awake.set(runner.knife_at_work());
    }

    /// What still runs or waits, apart from jobs, and is lost when FlatCraft
    /// quits now: a long command, files that are looked at for an import, a
    /// handwriting that is added, or an OK of Arrange once by shape.
    fn at_work(&self) -> Option<String> {
        if self.long.busy() {
            return Some(self.long.note().unwrap_or_else(|| "Working...".into()));
        }
        let shapes = &self.ui.prepare.shape_preview;
        (self.ui.import_ask.looks_into())
            .or_else(|| self.ui.settings.handwriting.checks())
            .or_else(|| (shapes.ok_waits()).then(|| shape_preview::ARRANGING.into()))
    }

    /// How many jobs are not finished (preparing, queued, waiting,
    /// running or paused), read off the session lock.
    pub fn unfinished_jobs(&self) -> usize {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        runner.unfinished()
    }

    /// True while a plotter over USB has the whole step of a running job
    /// and FlatCraft watches it cut (or it is paused on its touchscreen).
    /// Never call it while holding the session lock.
    pub fn watching_a_plotter(&self) -> bool {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        runner.jobs().iter().any(|j| {
            matches!(
                j.state,
                flatcraft_engine::jobs::state::JobState::Running {
                    phase: flatcraft_engine::jobs::JobPhase::Cutting
                        | flatcraft_engine::jobs::JobPhase::PausedOnPlotter,
                    ..
                }
            )
        })
    }

    /// Seeds the random rolls of the easter eggs.
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.rng = rng::XorShift::new(seed);
        self
    }

    /// The Documents folder, where the folder picker of a machine without
    /// a folder starts. Only `main` looks it up.
    pub fn with_documents_dir(mut self, dir: PathBuf) -> Self {
        self.documents_dir = Some(dir);
        self
    }

    /// Uses these file dialogs instead of the platform ones.
    pub fn with_file_picker(mut self, picker: impl files::FilePicker + 'static) -> Self {
        self.files = Box::new(picker);
        self
    }

    /// Installs the macOS menu bar. Call it once the event loop runs.
    #[cfg(target_os = "macos")]
    pub fn install_menu(&mut self, ctx: &egui::Context) {
        let model = self.menu_model(ctx, None);
        match menu::AppMenu::install(ctx, model) {
            Ok(m) => self.menu = Some(m),
            Err(e) => eprintln!("warning: cannot install the menu bar: {e}"),
        }
    }

    /// What the menu bar shows now, for the document `snap` (none on
    /// Home and in Jobs).
    pub fn menu_model(
        &self,
        ctx: &egui::Context,
        snap: Option<&prepare::Snapshot>,
    ) -> menu_model::MenuModel {
        let (can_undo, can_redo, recent) = {
            let s = lock(&self.session);
            let doc = s.doc();
            (
                doc.undo.can_undo(),
                doc.undo.can_redo(),
                s.prefs.recent_projects.clone(),
            )
        };
        menu_model::MenuModel::build(&menu_model::MenuInput {
            workspace: self.ui.workspace,
            snap,
            prepare: &self.ui.prepare,
            can_undo,
            can_redo,
            text_focused: text_keys(ctx),
            // The Send button's own gate: no item that the button dims.
            send_ready: snap.is_some_and(|sn| cut::send_gate(&self.ui.cut, sn).is_ok()),
            selected_ready: snap.is_some_and(|sn| cut::selected_gate(&self.ui.cut, sn).is_ok()),
            file_ready: snap.is_some_and(|sn| cut::file_gate(&self.ui.cut, sn).is_ok()),
            recent: &recent,
            modal: modal_open(self),
        })
    }

    /// Updates the menu bar to the state of this frame. Only a model that
    /// differs from the last one touches the muda items.
    #[cfg(target_os = "macos")]
    fn refresh_menu(&mut self, ctx: &egui::Context, snap: Option<&prepare::Snapshot>) {
        if self.menu.is_none() {
            return;
        }
        let model = self.menu_model(ctx, snap);
        if let Some(menu) = self.menu.as_mut() {
            menu.update(model);
        }
    }

    /// Runs a menu item that needs the snapshot or the keyboard focus.
    fn run_menu(&mut self, ctx: &egui::Context, cmd: menu_model::Cmd) {
        use menu_model::Cmd;
        let key = |key: egui::Key, shift: bool| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers {
                shift,
                ..egui::Modifiers::COMMAND
            },
        };
        let text = text_keys(ctx);
        match cmd {
            // The menu has the keys, so a text field gets them from here.
            Cmd::Undo | Cmd::Redo | Cmd::SelectAll if text => {
                self.injected.push(match cmd {
                    Cmd::SelectAll => key(egui::Key::A, false),
                    _ => key(egui::Key::Z, cmd == Cmd::Redo),
                });
            }
            Cmd::Undo | Cmd::Redo => {
                let active = lock(&self.session).doc().id();
                let a = if cmd == Cmd::Undo {
                    Action::Undo(active)
                } else {
                    Action::Redo(active)
                };
                self.apply_one(ctx, a);
            }
            // Like the Send menu's item (a late click does nothing).
            Cmd::SaveFile => {
                if self.ui.workspace != Workspace::Prepare || text {
                    return;
                }
                let snap = prepare::snapshot(self, ctx);
                if cut::file_gate(&self.ui.cut, &snap).is_ok() {
                    let a = Action::SaveFile {
                        doc_id: snap.doc_id,
                        plotter_id: Some(snap.job.plotter_id.clone()),
                    };
                    self.apply_one(ctx, a);
                }
            }
            Cmd::PutOnCutList => {
                if text {
                    return;
                }
                let snap = prepare::snapshot(self, ctx);
                if let Some(a) = put_on_list::of_menu(self.ui.workspace, &snap) {
                    self.apply_one(ctx, a);
                }
            }
            // Like the Send menu's item: only in Prepare, and only while its
            // gate lets it run (a late click does nothing).
            Cmd::SendSelected => {
                if self.ui.workspace != Workspace::Prepare || text {
                    return;
                }
                let snap = prepare::snapshot(self, ctx);
                if cut::selected_gate(&self.ui.cut, &snap).is_ok() {
                    let a = Action::SendSelected {
                        doc_id: snap.doc_id,
                        plotter_id: snap.job.plotter_id.clone(),
                        ids: snap.selection.iter().copied().collect(),
                    };
                    self.apply_one(ctx, a);
                }
            }
            // The text of a focused text field.
            Cmd::Cut if text => ctx.send_viewport_cmd(egui::ViewportCommand::RequestCut),
            Cmd::Copy if text => ctx.send_viewport_cmd(egui::ViewportCommand::RequestCopy),
            Cmd::Paste if text => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            Cmd::PasteInPlace | Cmd::PasteAs(_) if text => {}
            // Paste as...: that kind only, where Paste puts it (a late
            // click on a row that cannot run does nothing).
            Cmd::PasteAs(kind) => {
                if self.ui.workspace != Workspace::Layout {
                    return;
                }
                let snap = prepare::snapshot(self, ctx);
                if clipboard::paste_kind_why(&snap, kind).is_none() {
                    let a = clipboard::paste_as_action(&snap, &self.ui.prepare, kind);
                    self.apply_one(ctx, a);
                }
            }
            // Else the objects in Layout, as their clipboard rows (a late
            // click on a row that cannot run does nothing).
            Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::PasteInPlace => {
                if self.ui.workspace != Workspace::Layout {
                    return;
                }
                let key = match cmd {
                    Cmd::Cut => clipboard::ClipKey::Cut,
                    Cmd::Copy => clipboard::ClipKey::Copy,
                    Cmd::Paste => clipboard::ClipKey::Paste,
                    _ => clipboard::ClipKey::PasteInPlace,
                };
                let snap = prepare::snapshot(self, ctx);
                let mut actions = Vec::new();
                clipboard::run_key(key, &snap, &mut self.ui.prepare, &mut actions);
                self.apply(ctx, actions);
            }
            Cmd::SelectAll
            | Cmd::Tool(_)
            | Cmd::LinkCopies
            | Cmd::Unlink
            | Cmd::ToggleCut
            | Cmd::ToggleHide
            | Cmd::PickKeep
            | Cmd::Rename
            | Cmd::Reconnect
            | Cmd::RevealSource
            | Cmd::CopySourcePath
            | Cmd::MoveToStep(_)
            | Cmd::ProjectIntoStep(_)
            | Cmd::MoveToNewStep
            | Cmd::ProjectIntoNewStep
            | Cmd::DetachProjection => {
                // The menu is dimmed outside Layout; a late click does
                // nothing. A text field keeps the keys of Duplicate, Import
                // and Delete.
                if self.ui.workspace != Workspace::Layout {
                    return;
                }
                if text
                    && matches!(cmd, Cmd::Tool(id) if tools::by_id(id).is_some_and(menu_model::has_shortcut))
                {
                    return;
                }
                let snap = prepare::snapshot(self, ctx);
                let ids: Vec<u64> = snap.selection.iter().copied().collect();
                let mut actions = Vec::new();
                match cmd {
                    Cmd::SelectAll => {
                        if !inside::select_all(&mut self.ui.prepare, &snap) {
                            actions.push(context_menu::select_all_action(&snap));
                        }
                    }
                    Cmd::Tool(id) => {
                        if let Some(t) = tools::by_id(id) {
                            t.run(&snap, &mut self.ui.prepare, &mut actions);
                        }
                    }
                    other => {
                        if let Some(item) =
                            menu_model::object_item(&other, &snap, &self.ui.prepare, &ids)
                        {
                            context_menu::run_item(
                                item,
                                &snap,
                                &mut self.ui.prepare,
                                &ids,
                                &mut actions,
                            );
                        }
                    }
                }
                self.apply(ctx, actions);
            }
            // These became their own actions (`Cmd::action`). No `_` arm:
            // a new command must be placed here or above.
            Cmd::About
            | Cmd::Settings
            | Cmd::Quit
            | Cmd::New
            | Cmd::Open
            | Cmd::OpenRecent(_)
            | Cmd::NoRecent
            | Cmd::Save
            | Cmd::SaveAs
            | Cmd::Export
            | Cmd::Close
            | Cmd::SendToFile
            | Cmd::Workspace(_)
            | Cmd::Simulation
            | Cmd::Journal
            | Cmd::Materials
            | Cmd::Help(_) => {}
        }
    }

    /// Shows a toast. It ages by [`FlatCraftApp::clock`].
    pub fn toast(&mut self, mut toast: Toast) {
        toast.created = Some((self.clock)());
        self.ui.toasts.push(toast);
    }

    /// Runs the actions the widgets collected.
    pub fn apply(&mut self, ctx: &egui::Context, mut actions: Vec<Action>) {
        // A value typed into a Position and size field counts before a
        // save, close or quit, also while its field keeps the focus (Cmd+S).
        if self.ui.prepare.fields.editing.is_some()
            && actions.iter().any(Action::needs_typed_values)
        {
            let mut typed = Vec::new();
            ribbon::finish_now(ctx, &mut self.ui.prepare, &mut typed);
            actions.splice(0..0, typed);
        }
        // Typed values first, in the order they came (a stable sort): they
        // were typed before the click that ended them.
        actions.sort_by_key(|a| !matches!(a, Action::RunIn { .. }));
        for action in actions {
            self.apply_one(ctx, action);
        }
    }

    /// `project.save` with the thumbnail drawn and the file written
    /// without the session lock (an agent can work meanwhile). Errors
    /// become toasts.
    fn save_project(&mut self, params: Value) -> Option<Value> {
        let result =
            flatcraft_engine::commands::project::save_unlocked(&self.session, params, Origin::User);
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.toast(Toast::error(person_text(&e)));
                None
            }
        }
    }

    fn execute(&mut self, id: &str, params: Value) -> Option<Value> {
        let result = lock(&self.session).execute(id, params, Origin::User);
        match result {
            Ok(v) => Some(v),
            Err(e) => {
                self.toast(Toast::error(person_text(&e)));
                None
            }
        }
    }

    /// The Send key: in Prepare, the same as the Send button when it could be
    /// pressed; otherwise a notice with the reason the button on screen
    /// gives (the compact Send's while the Plan panel is folded).
    fn send_key(&mut self, ctx: &egui::Context, doc_id: u64) {
        if self.ui.workspace != Workspace::Prepare {
            self.toast(Toast::info(cut::SEND_KEY_ONLY_IN_CUT));
            return;
        }
        // A value still being typed counts only when its field is left: a
        // key press does not leave it, so the job would go with the old
        // value.
        if ctx.text_edit_focused() {
            self.toast(Toast::info(cut::SEND_KEY_FINISH_TYPING));
            return;
        }
        let snap = prepare::snapshot_with(self, ctx, true);
        if snap.doc_id != doc_id {
            return;
        }
        match cut::send_gate(&self.ui.cut, &snap) {
            Ok(()) => {
                let mut more = Vec::new();
                cut::send(&snap, &mut more);
                self.apply(ctx, more);
            }
            // With the panel folded, the compact Send's text: the
            // panel's cards and the save area are not on screen.
            Err(why) if self.ui.prepare.panels.collapsed(rails::SidePanel::Cut) => {
                self.toast(Toast::info(cut::compact_reason(why)));
            }
            Err(why) => self.toast(Toast::info(why)),
        }
    }

    /// The sends to the simulator the window did not start itself (an
    /// agent's), every one since the last frame, oldest first. Each waits
    /// for its job on the runner: while Jobs shows, the job is picked and
    /// its run plays there; elsewhere a notice names its document and
    /// shows the job in Jobs. The window's own sends play from their reply
    /// (`sent`, `landed_elsewhere`).
    fn pump_simulator_sends(&mut self) {
        use flatcraft_engine::session::Origin;
        let now = (self.clock)();
        {
            let s = lock(&self.session);
            for note in s.simulator_sends_since(self.simulator_sends_seen) {
                self.simulator_sends_seen = note.count;
                if note.origin != Origin::User {
                    self.agent_sims.push(AgentSim {
                        doc_id: note.doc_id,
                        run: valid_sim(&s, note.doc_id),
                        at: now,
                    });
                }
            }
        }
        if self.agent_sims.is_empty() {
            return;
        }
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let jobs = runner.jobs();
        for send in std::mem::take(&mut self.agent_sims) {
            // The oldest agent's one-step Simulator job of its document
            // that no send took yet.
            let job = jobs
                .iter()
                .filter(|j| !self.ui.jobs.played.contains_key(&j.id))
                .find(|j| {
                    runner.frozen(j.id).is_some_and(|f| {
                        one_step_sim(&f)
                            && f.origin != Origin::User
                            && f.at_click.as_ref().is_some_and(|c| c.doc_id == send.doc_id)
                    })
                })
                .map(|j| j.id);
            match job {
                Some(id) => self.agent_simulated(id, send.doc_id, send.run),
                None if now.saturating_duration_since(send.at) < AGENT_SIM_WAIT => {
                    self.agent_sims.push(send);
                }
                None => {
                    let name = self.doc_name(send.doc_id);
                    self.toast(Toast::info(simulated_in(&name)));
                }
            }
        }
    }

    /// An agent's send to the simulator played as the job `id` of the
    /// document `doc_id`: while Jobs shows and the pick is free
    /// ([`Self::pick_is_free`]) or on this job already, the job is picked
    /// and `run` plays (the holodeck toast at its end); else, or with
    /// nothing to play, a notice names the document and shows the job in
    /// Jobs.
    fn agent_simulated(
        &mut self,
        id: flatcraft_engine::jobs::JobId,
        doc_id: u64,
        run: Option<std::sync::Arc<flatcraft_engine::simulate::SimRun>>,
    ) {
        let run = self.keep_sent_run(id, run);
        let jobs = std::sync::Arc::clone(&lock(&self.session).jobs).jobs();
        match run {
            // Also when the list picked the job by itself already, while
            // it is still live.
            Some(run)
                if self.ui.workspace == Workspace::Jobs
                    && (self.ui.jobs.picks(id) || self.pick_is_free(&jobs)) =>
            {
                self.show_job(id);
                self.ui.jobs.sim.play_step(id, 0, run);
            }
            _ => {
                let name = self.doc_name(doc_id);
                self.toast(
                    Toast::info(simulated_in(&name)).with_action(toasts::ToastAction::ShowJob(id)),
                );
            }
        }
    }

    /// Plays the steps of a Simulator job of several steps in the Jobs
    /// preview, one after the other, each once it ran: the run the step
    /// froze at the click. One step plays at a time, only while Jobs shows
    /// and its job is picked; the pick then follows the step. The person's
    /// send picks its job (`sent`); an agent's job takes the pick for its
    /// first step only while that is free ([`Self::pick_is_free`]). A step
    /// nobody watches counts as played at once, so the job never waits for
    /// a playback nobody sees. While a
    /// job's step waits to play or plays, its next check waits too
    /// ([`Self::sim_holds`]), so the pause card comes between the steps as
    /// on a plotter.
    fn pump_sim_jobs(&mut self) {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let jobs = runner.jobs();
        let listed = |id: &flatcraft_engine::jobs::JobId| jobs.iter().any(|j| j.id == *id);
        self.ui.jobs.played.retain(|id, _| listed(id));
        self.ui.jobs.sent_runs.retain(|id, _| listed(id));
        // A job stopped, failed or cancelled while its step plays ends the
        // playback quietly: its end is no news.
        if let Some((id, _)) = self.ui.jobs.sim.playing_job() {
            let job = jobs.iter().find(|j| j.id == id);
            if job.is_none_or(|j| ended_early(&j.state)) {
                self.ui.jobs.sim.end_job_play();
            }
        }
        let in_jobs = self.ui.workspace == Workspace::Jobs;
        for j in &jobs {
            let Some(frozen) = runner.frozen(j.id) else {
                continue;
            };
            if !simulated(&frozen) {
                continue;
            }
            // The person's own send whose reply the window did not take
            // yet: its reply shows the job in Jobs first (`sent`).
            let replying = frozen.origin == flatcraft_engine::session::Origin::User
                && frozen
                    .at_click
                    .as_ref()
                    .is_some_and(|c| self.long.sending(c.doc_id));
            if replying {
                continue;
            }
            let done = j
                .steps
                .iter()
                .take_while(|(_, st)| *st == flatcraft_engine::jobs::StepState::Done)
                .count();
            loop {
                let played = self.ui.jobs.played.entry(j.id).or_insert(0);
                if *played >= done {
                    break;
                }
                let i = *played;
                let picked = self.ui.jobs.picks(j.id);
                let watched = in_jobs
                    && (picked
                        || (i == 0
                            && frozen.origin != flatcraft_engine::session::Origin::User
                            && self.pick_is_free(&jobs)));
                // One step plays at a time: a watched one waits for it.
                if watched && self.ui.jobs.sim.playing_job().is_some() {
                    break;
                }
                self.ui.jobs.played.insert(j.id, i + 1);
                let Some(step) = frozen.steps.get(i) else {
                    continue;
                };
                if let Some(why) = &step.sim_error {
                    self.toast(Toast::info(sim_skipped_text(i + 1, why)));
                    continue;
                }
                let Some(sim) = &step.sim else {
                    continue;
                };
                if !watched {
                    continue;
                }
                if !picked {
                    self.show_job(j.id);
                }
                self.ui.jobs.picked = Some(jobs::Pick::new(jobs::tree::RowKey::Job(j.id), Some(i)));
                self.ui
                    .jobs
                    .sim
                    .play_step(j.id, i, std::sync::Arc::clone(&sim.0));
                break;
            }
        }
    }

    /// Whether an agent's Simulator job may take the pick to play: never
    /// from a job of `jobs` (the runner's) that is still live, or whose
    /// playback goes on.
    fn pick_is_free(&self, jobs: &[flatcraft_engine::jobs::JobView]) -> bool {
        let st = &self.ui.jobs;
        st.sim.playing_job().is_none()
            && !jobs.iter().any(|j| j.state.is_active() && st.picks(j.id))
    }

    /// Keeps `run` as the run of the one-step Simulator job `id` and
    /// returns it, when it is the run of the design the job was sent
    /// with; `None` (and nothing kept) for a run of a later state.
    fn keep_sent_run(
        &mut self,
        id: flatcraft_engine::jobs::JobId,
        run: Option<std::sync::Arc<flatcraft_engine::simulate::SimRun>>,
    ) -> Option<std::sync::Arc<flatcraft_engine::simulate::SimRun>> {
        self.ui.jobs.played.insert(id, 1);
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let click = runner.frozen(id)?.at_click?;
        let run =
            run.filter(|r| r.key.doc_id == click.doc_id && r.key.doc_revision == click.revision)?;
        self.ui
            .jobs
            .sent_runs
            .insert(id, std::sync::Arc::clone(&run));
        Some(run)
    }

    /// The run the Jobs preview shows for the pick: a step of a Simulator
    /// job with a run (a one-step send's, or what the step froze at the
    /// click). A job of several steps picked as a whole keeps the step
    /// that shows. Anything else shows no run, and a playback ends
    /// quietly. Never call it while holding the session lock.
    pub(crate) fn follow_sim_pick(&mut self) {
        let want = self.ui.jobs.picked.as_ref().and_then(|p| {
            let jobs::tree::RowKey::Job(id) = p.key else {
                return None;
            };
            let shown = self.ui.jobs.sim.job_step();
            if let Some(run) = self.ui.jobs.sent_runs.get(&id) {
                return p
                    .step
                    .is_none_or(|i| i == 0)
                    .then(|| (id, 0, Some(std::sync::Arc::clone(run))));
            }
            match p.step {
                None => shown.filter(|(j, _)| *j == id).map(|(j, i)| (j, i, None)),
                Some(i) if shown == Some((id, i)) => Some((id, i, None)),
                Some(i) => {
                    let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
                    let frozen = runner.frozen(id)?;
                    let run = std::sync::Arc::clone(&frozen.steps.get(i)?.sim.as_ref()?.0);
                    Some((id, i, Some(run)))
                }
            }
        });
        let sim = &mut self.ui.jobs.sim;
        match want {
            None => sim.end_job_play(),
            Some((id, i, Some(run))) if sim.job_step() != Some((id, i)) => {
                sim.show_step(id, i, run);
            }
            Some(_) => {}
        }
    }

    /// True while a step of the Simulator job `id` waits to play or plays
    /// in the Jobs preview: its next check waits for it.
    pub fn sim_holds(&self, id: flatcraft_engine::jobs::JobId) -> bool {
        if self.ui.jobs.sim.playing_job().is_some_and(|(j, _)| j == id) {
            return true;
        }
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let Some(view) = runner.get(id) else {
            return false;
        };
        let done = view
            .steps
            .iter()
            .take_while(|(_, st)| *st == flatcraft_engine::jobs::StepState::Done)
            .count();
        runner.frozen(id).is_some_and(|f| simulated(&f))
            && self.ui.jobs.played.get(&id).copied().unwrap_or(0) < done
    }

    /// True when the end of the playback that just ended is news: the last
    /// step of a Simulator job, also while a one-step send's job is still
    /// in line behind another (its run played at the send). A job
    /// stopped, failed or cancelled meanwhile, or one with steps still to
    /// come, says nothing.
    fn sim_end_is_news(&self) -> bool {
        let Some((id, step)) = self.ui.jobs.sim.job_step() else {
            return false;
        };
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        runner.frozen(id).is_some_and(|f| step + 1 == f.steps.len())
            && runner.get(id).is_some_and(|j| !ended_early(&j.state))
    }

    /// Saves the answers of "How did it go?" about the cut `entry`: the
    /// blocks of the two questions, then the grid of each force ladder
    /// that has a rated square. The toast says what came of it: "This is
    /// your setting now" when a step worked. A saved rating of the blocks
    /// marks the new blade itself; else, once a ladder is saved, the tick
    /// marks the machine here. A part that fails says which. With
    /// `loaded` (the Journal's copy of the entry) the rating is saved from
    /// that copy, so an entry only in an archive is rated too.
    fn record_outcome(
        &mut self,
        entry: &str,
        blocks: &[flatcraft_engine::materials::StepAnswer],
        ladders: &[outcome::LadderAnswers],
        note: &str,
        new_blade: bool,
        loaded: Option<&flatcraft_engine::cutlog::CutEntry>,
    ) {
        let mut worked = false;
        let mut saved = 0;
        // The rating of the blocks marked the new blade.
        let mut blade_marked = false;
        let mut failed: Vec<String> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        {
            let mut s = lock(&self.session);
            if !blocks.is_empty() {
                let rated = match loaded {
                    Some(e) => s.record_rating_loaded(e, blocks, note, new_blade),
                    None => s.record_rating(entry, blocks, note, new_blade),
                };
                match rated {
                    Ok(r) => {
                        saved += 1;
                        blade_marked = true;
                        worked = r.worked;
                        warnings.extend(r.warning);
                    }
                    Err(e) => failed.push(format!("{}{e}", outcome::NOT_SAVED)),
                }
            }
            for (run, squares) in ladders {
                // The note goes with the questions when there are some.
                let note = if blocks.is_empty() { note } else { "" };
                let rated = match loaded {
                    Some(e) => s.record_ladder_loaded(e, *run, squares, note),
                    None => s.record_ladder(entry, *run, squares, note),
                };
                match rated {
                    Ok(warning) => {
                        saved += 1;
                        warnings.extend(warning);
                    }
                    Err(e) => failed.push(format!("The force ladder was not saved: {e}")),
                }
            }
            if !blade_marked && new_blade && saved > 0 {
                let cut = match loaded {
                    Some(e) => Some(e.clone()),
                    None => s.cut_log().get(entry).cloned(),
                };
                let rated: Vec<u32> = ladders.iter().map(|(run, _)| *run).collect();
                if let Some(cut) = cut
                    && let Err(e) = s.mark_new_blade_of(&cut, &rated)
                {
                    warnings.push(format!("The new blade was not noted: {e}"));
                }
            }
        }
        if saved > 0 {
            let text = if worked {
                outcome::SAVED_SETTING
            } else {
                outcome::SAVED
            };
            self.toast(Toast::success(text));
        }
        for w in warnings {
            self.toast(Toast::warning(w));
        }
        for f in failed {
            self.toast(Toast::error(f));
        }
    }

    /// Folds the test cut cards of the materials whose send went through.
    fn fold_sent(&mut self, ctx: &egui::Context) {
        for m in std::mem::take(&mut self.ui.sent_materials) {
            materials::fold_test_cut(ctx, &m);
        }
    }

    /// Why Send rests now for the document `doc_id`
    /// ([`cut::CutState::send_rest`]): a send of it runs or waits, or one
    /// went out a moment ago. While it rests, a repaint is asked for the
    /// moment it ends, so the button comes back by itself.
    pub fn send_rest(&self, ctx: &egui::Context, doc_id: u64) -> Option<&'static str> {
        let now = (self.clock)();
        let why = self.ui.cut.send_rest(
            doc_id,
            self.long.sending(doc_id) || self.sends.sending(doc_id),
            now,
        );
        if why == Some(cut::SENT_JUST_NOW)
            && let Some((_, at)) = self.ui.cut.sent_at
        {
            ctx.request_repaint_after(
                cut::SEND_REST.saturating_sub(now.saturating_duration_since(at)),
            );
        }
        why
    }

    /// `job.send` of `doc_id` for the plotter `plotter_id` the person
    /// clicked for. Nothing is sent while Send rests ([`Self::send_rest`]):
    /// a double click, or a click that waited behind a busy frame, sends
    /// once. The plotter is compared under the same lock the send starts
    /// under: when it is another one now, nothing is sent
    /// ([`flatcraft_engine::unlocked::PLOTTER_CHANGED`]).
    ///
    /// A send to the simulator plans and simulates off the session lock
    /// on a worker, like the other long commands, and it only ever
    /// simulates (it checks the plotter again when it runs). Every other
    /// send goes to the machine picked in the Prepare bar (else the
    /// document's machine) and sends the job the Plan panel planned and
    /// shows, without planning again under the lock; when the document
    /// changed since (an agent, or a value committed by the click itself),
    /// it is queued at once as Preparing and planned on the runner
    /// ([`sends`]), so the window never freezes on Send.
    fn send(&mut self, ctx: &egui::Context, doc_id: u64, plotter_id: &str) {
        if self.send_rest(ctx, doc_id).is_some() {
            return;
        }
        let material = lock(&self.session)
            .docs
            .iter()
            .find(|d| d.id() == doc_id)
            .map(|d| active_material(&d.document));
        match self.save_first(ctx, doc_id, plotter_id, cut::CHECK_SAVE_FIRST) {
            SaveFirst::No => {}
            SaveFirst::Held => return,
            SaveFirst::Save(target) => {
                self.save_and_send(ctx, doc_id, plotter_id, None, target, material);
                return;
            }
        }
        let then = long::Then::Command {
            doc_id: Some(doc_id),
        };
        if flatcraft_device::imitated(plotter_id).is_some() {
            let changed = {
                let s = lock(&self.session);
                s.doc_index(doc_id)
                    .ok()
                    .is_some_and(|i| s.docs[i].document.job.plotter_id != plotter_id)
            };
            if changed {
                self.toast(Toast::error(flatcraft_engine::unlocked::PLOTTER_CHANGED));
                return;
            }
            self.run_long(long::LongJob {
                work: long::Work::SimulatorSend {
                    doc_id,
                    plotter_id: plotter_id.to_string(),
                },
                then,
            });
            return;
        }
        match self.queue_send(doc_id, plotter_id) {
            Ok(id) => self.follow_send(ctx, id, doc_id, material, false),
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// Queues the send of `doc_id` to `plotter_id` on the machine picked in
    /// the Prepare bar (else the document's machine), with the plan the Plan
    /// panel shows when it is still the document's. The window never waits
    /// on the runner: the job is queued (planned there first when the plan
    /// shown is not the document's now) and its reply comes in
    /// `pump_sends` once [`Self::follow_send`] watches it.
    fn queue_send(
        &mut self,
        doc_id: u64,
        plotter_id: &str,
    ) -> Result<flatcraft_engine::jobs::JobId, CommandError> {
        let planned = self.ui.cut.planned(doc_id);
        self.keep_designs();
        let machine = self.goes_to_machine(doc_id);
        flatcraft_engine::unlocked::queue_window_send(
            &self.session,
            doc_id,
            plotter_id,
            machine.as_deref(),
            planned,
        )
    }

    /// Follows the queued send `id` of `doc_id` (see [`sends`]): Send
    /// rests while it is out (`Sends::sending`), and a moment after it went
    /// through. `only`: a one-off send (Send selected only).
    fn follow_send(
        &mut self,
        ctx: &egui::Context,
        id: flatcraft_engine::jobs::JobId,
        doc_id: u64,
        material: Option<String>,
        only: bool,
    ) {
        self.ui.cut.last_job.insert(doc_id, id);
        self.sends.watch(sends::Pending {
            id,
            doc_id: Some(doc_id),
            material,
            only,
        });
        self.pump_sends(ctx);
    }

    /// Send selected only: a one-off send of the objects `ids` of `doc_id`
    /// to the plotter `plotter_id`, like [`Self::send`]: nothing goes out
    /// while Send rests, it goes to the machine picked in the Prepare bar, and
    /// it is always planned on the runner for the selection alone
    /// ([`flatcraft_engine::unlocked::queue_window_send_only`]). A
    /// refusal (a simulator, nothing selected is cut) is a toast.
    fn send_selected(&mut self, ctx: &egui::Context, doc_id: u64, plotter_id: &str, ids: &[u64]) {
        // Taken first, so a send that stops early leaves no stale mark.
        let test = self.ui.cut.test_send.take() == Some(doc_id);
        if self.send_rest(ctx, doc_id).is_some() {
            return;
        }
        let material = lock(&self.session)
            .docs
            .iter()
            .find(|d| d.id() == doc_id)
            .map(|d| active_material(&d.document));
        self.keep_designs();
        let machine = self.goes_to_machine(doc_id);
        let ids: std::collections::BTreeSet<_> = ids
            .iter()
            .map(|id| flatcraft_core::document::ObjectId(*id))
            .collect();
        // Send would cut the whole design: the way back is the button
        // that asked for this one-off.
        let unseen = if test {
            cut::CHECK_SAVE_FIRST_TEST
        } else {
            cut::CHECK_SAVE_FIRST_SELECTED
        };
        match self.save_first(ctx, doc_id, plotter_id, unseen) {
            SaveFirst::No => {}
            SaveFirst::Held => return,
            SaveFirst::Save(target) => {
                self.save_and_send(ctx, doc_id, plotter_id, Some(ids), target, material);
                return;
            }
        }
        match flatcraft_engine::unlocked::queue_window_send_only(
            &self.session,
            doc_id,
            plotter_id,
            machine.as_deref(),
            ids,
        ) {
            Ok(id) => self.follow_send(ctx, id, doc_id, material, true),
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// What the save area above Send says about a send of `doc_id` to
    /// `plotter_id` now (see [`cut::offer_case`]). Nothing is saved with a
    /// choice the person did not see: when the area was not on screen
    /// (the compact Send, the Send key or the menu with the panel folded,
    /// outside Prepare, Cut the test on the first frame of Prepare), the window
    /// goes to Prepare, opens the Plan panel (at a width where Auto folds it,
    /// that stores Open, as a click on the rail does) and says so with
    /// `unseen` (which names the button to press again); nothing is sent.
    /// The area's holds come before its target: a ticked box without a
    /// folder has no target and must never send unsaved.
    fn save_first(
        &mut self,
        ctx: &egui::Context,
        doc_id: u64,
        plotter_id: &str,
        unseen: &'static str,
    ) -> SaveFirst {
        if flatcraft_device::imitated(plotter_id).is_some() {
            return SaveFirst::No;
        }
        let case = {
            let s = lock(&self.session);
            let Ok(i) = s.doc_index(doc_id) else {
                return SaveFirst::No;
            };
            let doc = &s.docs[i];
            let plotter = s.profiles.plotter(plotter_id).ok();
            let pick = s.goes_to(doc_id).machine;
            let pick = pick.as_ref();
            let choice = cut_bar::MachineChoice::of(&s, pick, plotter_id, plotter.as_ref());
            cut::offer_case(
                choice.cut_plotter.as_ref(),
                doc.path.as_deref(),
                doc.dirty,
                s.prefs.offer_save,
            )
        };
        let Some(case) = case else {
            return SaveFirst::No;
        };
        let pass = ctx.cumulative_pass_nr();
        let seen = self.ui.cut.offer_seen(doc_id, pass);
        let held = |why: &'static str| (why, false);
        let saving = self.ui.cut.saving == Some(doc_id);
        let answer = match self.ui.cut.offer_in(doc_id, &case) {
            _ if saving => Err(held(save_offer::SAVING_FIRST)),
            Some(offer) if seen => match offer.blocked(save_offer::Where::File) {
                Some(why) => Err(held(why)),
                None => match offer.target() {
                    Some(_) if self.saver.busy() => Err(held(save_offer::SAVE_BUSY)),
                    Some(target) => Ok(Some(target)),
                    None => Ok(None),
                },
            },
            _ => Err((unseen, true)),
        };
        match answer {
            Ok(Some(target)) => SaveFirst::Save(target),
            Ok(None) => SaveFirst::No,
            Err((why, open)) => {
                if open {
                    self.ui.workspace = Workspace::Prepare;
                    self.ui
                        .prepare
                        .panels
                        .set_collapsed(rails::SidePanel::Cut, false);
                }
                self.toast(Toast::info(why));
                ctx.request_repaint();
                SaveFirst::Held
            }
        }
    }

    /// Saves `doc_id` to `target` on the save worker, then queues its send
    /// to `plotter_id` (`only`: Send selected only's objects); the reply
    /// comes in [`Self::pump_saves`]. Send waits meanwhile
    /// ([`save_offer::SAVING_FIRST`]).
    fn save_and_send(
        &mut self,
        ctx: &egui::Context,
        doc_id: u64,
        plotter_id: &str,
        only: Option<std::collections::BTreeSet<flatcraft_core::document::ObjectId>>,
        target: flatcraft_engine::save_offer::SaveTarget,
        material: Option<String>,
    ) {
        self.keep_designs();
        let machine_id = self.goes_to_machine(doc_id);
        let work = save_offer::SaveWork::AndSend {
            doc_id,
            plotter_id: plotter_id.to_string(),
            machine_id,
            only,
            target,
        };
        let after = save_offer::After::Send { doc_id, material };
        if !self.saver.start(ctx, &self.session, work, after) {
            self.toast(Toast::info(save_offer::SAVE_BUSY));
            return;
        }
        self.ui.cut.saving = Some(doc_id);
        if let Some(offer) = self.ui.cut.offer_of(doc_id) {
            offer.saving = true;
            offer.error = None;
        }
        ctx.request_repaint();
    }

    /// Cut the test (the test cut card's button and the troubleshooter's
    /// test cut item): reuses a Peel test pattern of `doc_id` that is
    /// shown, cut and not cut alone (and selects it), or adds one on a
    /// free spot of the mat (`tools.test_patterns {preset: peel_test,
    /// place: free_spot}`, one undo step, selected). Then it goes to Prepare
    /// and leaves the one-off send of just that pattern to the Prepare
    /// workspace's next frame ([`cut::CutState::pending_selected`]), which
    /// fires it with Send selected only's gate. Without room the test goes
    /// into a new project ([`Self::test_in_new_project`]). Another refusal
    /// is a toast, and nothing more happens.
    pub fn cut_the_test(&mut self, doc_id: u64) {
        let reuse = {
            let s = lock(&self.session);
            let doc = &s.doc().document;
            (s.doc().id() == doc_id)
                .then(|| {
                    doc.objects
                        .iter()
                        .find(|o| {
                            o.test_pattern.as_ref().is_some_and(|p| {
                                p.tests.len() == 1
                                    && p.tests
                                        .contains(&flatcraft_core::test_pattern::PatternTest::Peel)
                            }) && flatcraft_engine::offset::object_is_cut(doc, o)
                        })
                        .map(|o| o.id.0)
                })
                .flatten()
        };
        let id = match reuse {
            Some(id) => {
                if self
                    .run_on(doc_id, "object.select", json!({ "ids": [id] }))
                    .is_none()
                {
                    return;
                }
                id
            }
            None => {
                if self.needs_new_project(doc_id, &MatTest::Peel) {
                    self.test_in_new_project(doc_id, &MatTest::Peel);
                    return;
                }
                let added = self.run_on(
                    doc_id,
                    "tools.test_patterns",
                    json!({ "preset": "peel_test", "place": "free_spot" }),
                );
                let Some(id) = added.and_then(|v| v["id"].as_u64()) else {
                    return;
                };
                id
            }
        };
        self.ui.workspace = Workspace::Prepare;
        self.ui.cut.pending_selected = Some((doc_id, vec![id]));
    }

    /// Adds the force ladder `test` to `doc_id` (`materials.force_ladder`),
    /// or puts it into a new project when the mat has no room for it.
    pub(crate) fn cut_the_ladder(&mut self, doc_id: u64, test: &MatTest) -> Option<LadderIn> {
        let MatTest::Ladder {
            material,
            machine,
            narrow,
        } = test
        else {
            return None;
        };
        if self.needs_new_project(doc_id, test) {
            return self
                .test_in_new_project(doc_id, test)
                .then_some(LadderIn::NewProject);
        }
        self.run_on(
            doc_id,
            "materials.force_ladder",
            json!({ "id": material, "machine": machine, "narrow": narrow }),
        )
        .map(|_| LadderIn::Document)
    }

    /// The force ladder `test` as a project of its own, from Home
    /// ([`test_project::open_from_home`]), shown in Layout. Returns
    /// whether it worked; a refusal is a toast and leaves no project.
    pub(crate) fn ladder_from_home(&mut self, test: &MatTest) -> bool {
        let made = test_project::open_from_home(&mut lock(&self.session), test);
        match made {
            Ok(_) => self.ui.workspace = Workspace::Layout,
            Err(ref e) => self.toast(Toast::error(person_text(e))),
        }
        made.is_ok()
    }

    /// Whether only a new project has room for `test`.
    fn needs_new_project(&self, doc_id: u64, test: &MatTest) -> bool {
        let s = lock(&self.session);
        s.doc().id() == doc_id && test_project::room(&s, test) == Ok(TestRoom::NewProject)
    }

    /// Puts `test` into a new project with the machine, mat and material
    /// of `doc_id` ([`test_project::open`]) and shows it in Prepare. Nothing is
    /// sent: the sheet of the design may still be on the mat, so the person
    /// loads a spare piece and presses Send. Returns whether it worked; a
    /// refusal is a toast and leaves no project behind.
    pub fn test_in_new_project(&mut self, doc_id: u64, test: &MatTest) -> bool {
        let made = {
            let mut s = lock(&self.session);
            (s.doc().id() == doc_id).then(|| test_project::open(&mut s, test))
        };
        let made = match made {
            None => {
                self.toast(Toast::warning(OTHER_DOC_ACTIVE));
                return false;
            }
            Some(Err(e)) => {
                self.toast(Toast::error(person_text(&e)));
                return false;
            }
            Some(Ok(made)) => made,
        };
        let cut = &mut self.ui.cut;
        cut.pending_selected = None;
        {
            let mut s = lock(&self.session);
            if let Some(machine) = s.goes_to(doc_id).machine {
                s.pick_machine(made.doc_id, Some(machine));
            }
        }
        self.ui.workspace = Workspace::Prepare;
        self.toast(Toast::info(materials::in_new_project(test, &made.material)));
        true
    }

    /// A send went to the engine: Send of its document rests for a moment
    /// ([`cut::SEND_REST`]).
    fn just_sent(&mut self, doc_id: Option<u64>) {
        if let Some(doc_id) = doc_id {
            self.ui.cut.sent_at = Some((doc_id, (self.clock)()));
        }
    }

    /// What the notice of the job `id`, which ended with `e`, says: which
    /// design failed on which machine, and why.
    fn failed_text(
        &self,
        runner: &flatcraft_engine::jobs::JobRunner,
        id: flatcraft_engine::jobs::JobId,
        e: &CommandError,
    ) -> String {
        let Some(view) = runner.get(id) else {
            return person_text(e);
        };
        let flatcraft_engine::jobs::state::JobState::Failed(why) = &view.state else {
            return person_text(e);
        };
        let name = self.shown_job_name(runner.frozen(id).as_deref(), &view.name);
        toasts::failed_notice(&name, &view.machine_name, why)
    }

    /// Takes the replies of the sends the runner prepared (see [`sends`])
    /// and listens to the runner for repaints. Every frame calls it.
    pub fn pump_sends(&mut self, ctx: &egui::Context) {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        self.sends.listen(&runner, ctx);
        for (pending, reply) in self.sends.take_ready(&runner) {
            match reply {
                // The job waits for a folder: the picker asks for it
                // (`pump_folder_waits`), and the send's reply comes once
                // the file is written.
                Ok(sent)
                    if sent.value["message"].as_str()
                        == Some(flatcraft_engine::jobs::state::WAITING_FOR_FOLDER) =>
                {
                    self.sends.park(pending);
                }
                // Not done yet: queued behind another job, or a knife job
                // at its start check. Nothing went out yet. The toast (with
                // its one-tap rating after a USB job) and the last sent job
                // come once, when it is done (`take_finished`). A job queued
                // behind another says so now (`sent`: "Queued." for a file
                // job, "Up next on ..." for a knife job); a knife job at its
                // start check gets the waiting notice (`pump_wait_notices`).
                Ok(sent) if sent.value["state"].as_str() != Some("done") => {
                    self.just_sent(pending.doc_id);
                    if sent.value["state"].as_str() == Some("queued") {
                        self.sent(&sent.value, None);
                    }
                    self.sends.later(pending);
                }
                Ok(sent) => {
                    self.just_sent(pending.doc_id);
                    let v = sent.land(&mut lock(&self.session));
                    self.sent(&v, pending.material);
                }
                // Told with the ticks that come back (`end_joined_jobs`).
                Err(_) if self.ui.jobs.together.made_here(pending.id) => {}
                Err(e) => self.toast(Toast::error(person_text(&e))),
            }
        }
        for (pending, reply) in self.sends.take_finished(&runner) {
            match reply {
                Ok(sent) => {
                    let v = sent.land(&mut lock(&self.session));
                    self.sent(&v, pending.material);
                }
                Err(_) if self.ui.jobs.together.made_here(pending.id) => {}
                Err(e) => {
                    let text = self.failed_text(&runner, pending.id, &e);
                    self.toast(Toast::error(text));
                }
            }
        }
        self.pump_folder_waits(ctx, &runner);
    }

    /// The Prepare bar's Add: a machine of the preset `preset_id`, saved with
    /// the machines another FlatCraft may have stored meanwhile, and
    /// picked for the document `doc_id` (its plotter preset becomes the
    /// machine's, one undo step).
    fn add_machine(&mut self, doc_id: u64, preset_id: &str) {
        let added = {
            let mut s = lock(&self.session);
            let info = s
                .profiles
                .plotters()
                .into_iter()
                .chain(s.profiles.developer_plotters())
                .find(|p| p.id == preset_id && !p.simulator);
            // A plotter over USB is added in Machines, where FlatCraft
            // sees which plotter it is (its serial).
            let usb = s.profiles.plotter(preset_id).is_ok_and(|p| {
                flatcraft_engine::machines::kind(&p) == flatcraft_engine::machines::MachineKind::Usb
            });
            info.filter(|_| !usb).map(|info| {
                let saves = s
                    .profiles
                    .plotter(&info.id)
                    .is_ok_and(|p| flatcraft_engine::machines::saves_files(&p));
                let mut id = None;
                let (fresh, written) =
                    flatcraft_engine::machines::Machines::update(&s.config_dir, &s.machines, |m| {
                        id = Some(m.add(&info, saves));
                    });
                s.take_machines(fresh);
                (id, written)
            })
        };
        let Some((Some(id), written)) = added else {
            let usb = lock(&self.session)
                .profiles
                .plotter(preset_id)
                .is_ok_and(|p| {
                    flatcraft_engine::machines::kind(&p)
                        == flatcraft_engine::machines::MachineKind::Usb
                });
            self.toast(Toast::error(if usb {
                crate::ui::manage_machines::USB_WHY.to_owned()
            } else {
                format!("The plotter preset '{preset_id}' is gone, so no machine was added.")
            }));
            return;
        };
        if let Err(e) = written {
            self.toast(Toast::error(format!(
                "The new machine works for now, but FlatCraft could not save it: {e}"
            )));
        }
        self.pick_machine(doc_id, Some(id), preset_id);
    }

    /// A pick in the Machine list ([`Action::PickMachine`]): the machine
    /// (or, with `None`, a simulator) becomes where the job of `doc_id`
    /// goes, and the document takes the plotter preset `plotter_id`.
    fn pick_machine(
        &mut self,
        doc_id: u64,
        machine: Option<flatcraft_engine::machines::MachineId>,
        plotter_id: &str,
    ) {
        lock(&self.session).pick_machine(doc_id, machine);
        let current = {
            let s = lock(&self.session);
            s.doc_index(doc_id)
                .ok()
                .map(|i| s.docs[i].document.job.plotter_id.clone())
        };
        if current.is_some_and(|c| c != plotter_id) {
            lock(&self.session).on_the_way(doc_id);
            self.run_on(
                doc_id,
                "job.set_plotter",
                serde_json::json!({ "id": plotter_id }),
            );
        }
    }

    /// The machine the button names for the design `doc_id`, so that a send
    /// goes there whatever changes meanwhile.
    fn goes_to_machine(&self, doc_id: u64) -> Option<String> {
        lock(&self.session).goes_to(doc_id).machine.map(|m| m.0)
    }

    /// Runs a command on the document `doc_id`, under one lock, only while
    /// it is still the active document. Errors become toasts.
    fn run_on(&mut self, doc_id: u64, command: &'static str, params: Value) -> Option<Value> {
        // Also job.send and the job controls: the runner never runs under
        // the session lock.
        if command == "arrange.auto" {
            self.ui.prepare.shape_preview.take_back(doc_id);
        }
        let by_shape = command == "arrange.auto" && params["fit"] == "shapes";
        if by_shape && self.long.has(command) {
            return None;
        }
        if by_shape || flatcraft_engine::unlocked::may_run_unlocked(command) {
            // A second click on a split that runs: its design is gone when
            // the first one is done.
            if command == "object.split_by_colour" && self.long.has(command) {
                return None;
            }
            if command == "object.split_by_colour" {
                self.split_asked(doc_id, &params);
            }
            // Off the session lock on a worker; its result is taken in
            // `finish_long`, in this frame when it is quick.
            self.run_long(long::LongJob {
                work: long::Work::Command {
                    doc_id: Some(doc_id),
                    command,
                    params,
                },
                then: long::Then::Command {
                    doc_id: Some(doc_id),
                },
            });
            return None;
        }
        // The kind of a group turned into a normal group, read before it
        // is gone, for the note on the members that waited outside.
        let mut plain_kind = None;
        let result = {
            let mut s = lock(&self.session);
            if s.doc().id() != doc_id {
                None
            } else {
                if command == "group.make_plain" {
                    plain_kind = params["group_id"].as_u64().and_then(|g| {
                        flatcraft_engine::auto_group::Kind::of_group(
                            &s.doc().document.tree(),
                            flatcraft_core::document::ObjectId(g),
                        )
                    });
                }
                Some(s.execute(command, params, Origin::User))
            }
        };
        match result {
            None => {
                self.toast(Toast::warning(OTHER_DOC_ACTIVE));
                None
            }
            Some(Err(e)) => {
                self.toast(Toast::error(person_text(&e)));
                None
            }
            Some(Ok(v)) => {
                self.after_command(command, &v);
                if let Some(note) = plain_kind.and_then(|k| auto_group::made_plain_note(k, &v)) {
                    self.toast(Toast::info(note));
                }
                Some(v)
            }
        }
    }

    /// Cut or Copy of `ids` in the window. What other apps get is taken
    /// first, under the lock and cheaply (a Cut takes the objects away),
    /// and written by the clipboard worker only when the command worked:
    /// a refused Cut writes nothing.
    fn copy_out(&mut self, doc_id: u64, ids: Vec<u64>, cut: bool) {
        let snap = {
            let s = lock(&self.session);
            (s.doc().id() == doc_id)
                .then(|| flatcraft_engine::paste::out::snapshot(&s, &ids).ok())
                .flatten()
        };
        let command = if cut { "object.cut" } else { "object.copy" };
        let done = self.run_on(doc_id, command, json!({ "ids": ids }));
        if let (Some(_), Some(snap)) = (done, snap) {
            self.sysclip.write(snap);
        }
    }

    /// Takes the clipboard worker's replies. Every frame calls it.
    pub fn pump_clipboard(&mut self) {
        for reply in self.sysclip.poll() {
            match reply {
                // Inside FlatCraft the copy worked; only other apps miss it.
                sysclip::Reply::Written(Err(e)) => {
                    eprintln!("flatcraft: other apps did not get the copy: {e}");
                }
                sysclip::Reply::Read(req, read) => self.paste_read(&req, read),
                sysclip::Reply::Written(Ok(())) | sysclip::Reply::Looked(_) => {}
            }
        }
    }

    /// Pastes what a read of the clipboard for `req` found: FlatCraft's
    /// own objects (`object.paste`), the bytes or words of another app
    /// (`object.paste_data`, a long command), the linked files (imported
    /// as a drop on the mat), or the card that says why nothing can be
    /// pasted. A clipboard that cannot be read leaves the
    /// object clipboard, as before there was a system clipboard.
    fn paste_read(&mut self, req: &sysclip::PasteRequest, read: sysclip::Read) {
        match read {
            sysclip::Read::Objects => {
                self.run_on(req.doc_id, "object.paste", clipboard::paste_params(req));
            }
            sysclip::Read::Data(params) => {
                self.run_on(req.doc_id, "object.paste_data", params);
            }
            // Only into the document the Paste was for, as `run_on`.
            sysclip::Read::Files(_) if lock(&self.session).doc().id() != req.doc_id => {
                self.toast(Toast::warning(OTHER_DOC_ACTIVE));
            }
            sysclip::Read::Files(files) => {
                self.import_into(import_ask::Target::Dropped(req.doc_id), files);
            }
            sysclip::Read::Nothing(u) => {
                let (title, detail) = sysclip::nothing_usable_text(u);
                self.toast(Toast::info(title).with_detail(detail));
            }
            sysclip::Read::NoCutLines => {
                self.toast(
                    Toast::info(sysclip::NOTHING_USABLE).with_detail(sysclip::NO_CUT_LINES_CARD),
                );
            }
            sysclip::Read::Changed => {
                self.toast(Toast::info(sysclip::CHANGED).with_detail(sysclip::CHANGED_CARD));
            }
            sysclip::Read::Unavailable if req.has_objects => {
                self.run_on(req.doc_id, "object.paste", clipboard::paste_params(req));
            }
            sysclip::Read::Unavailable => {
                self.toast(Toast::info(flatcraft_engine::clipboard::NOTHING_TO_PASTE))
            }
        }
    }

    /// Until when this frame may still wait for work it starts: one budget
    /// of [`long::LONG_WAIT`] per frame, shared by the long commands and
    /// the Prepare plan. Outside a frame, a fresh budget.
    pub fn frame_deadline(&self) -> Instant {
        self.frame_deadline
            .unwrap_or_else(|| Instant::now() + long::LONG_WAIT)
    }

    /// Takes the finished lines of the handwriting, says why it did not
    /// work where the Handwriting section does not, and looks whether an
    /// agent writes. Every frame calls it before its snapshot, so the frame
    /// that hears of the end already has the new writing. Never waits for
    /// the session.
    pub fn pump_handwriting(&mut self, ctx: &egui::Context) {
        let st = &mut self.ui.prepare.handwriting;
        let why = st.poll();
        let lost = st.look_at_agent(ctx, &self.session);
        if lost && why.is_none() {
            self.toast(Toast::warning(WORDS_CLOSED));
        }
        if let Some(why) = why {
            self.toast(Toast::warning(why));
        }
    }

    /// Takes what Arrange once by shape worked out, starts what waits, and
    /// stores it once OK is taken. Every frame calls it.
    fn pump_shapes(&mut self, ctx: &egui::Context) {
        let p = &mut self.ui.prepare;
        if (p.panel.as_ref()).is_none_or(|p| p.kind != arrange::PanelKind::ArrangeOnce) {
            if p.shape_preview.stop() {
                self.toast(Toast::info(shape_preview::DROPPED));
            }
            return;
        }
        p.shape_preview.poll(ctx, &self.session);
        let Some((ask, made, remember)) = p.shape_preview.taken() else {
            return;
        };
        match made.and_then(|made| made.store(&self.session)) {
            Ok(Some(reply)) => {
                p.panel = None;
                self.remember_packed(ask.doc_id, &ask.params, &reply);
                let p = &mut self.ui.prepare;
                p.panel_last.extend(remember.clone());
                self.apply_one(ctx, Action::RememberCards(remember));
                let active = lock(&self.session).doc().id();
                if ask.doc_id == active {
                    self.after_command("arrange.auto", &reply);
                } else {
                    // Another tab was picked in another workspace.
                    self.landed_elsewhere("arrange.auto", ask.doc_id, &reply);
                }
            }
            // Something changed since: once more, for the same OK.
            Ok(None) => {
                p.shape_preview.want(ask);
                p.shape_preview.take(remember);
                p.shape_preview.poll(ctx, &self.session);
            }
            Err(e) if e == flatcraft_engine::unlocked::closed("arrange.auto") => {
                p.panel = None;
                self.toast(Toast::warning(person_text(&e)));
            }
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// Keeps what Arrange once with `params` packed by shape in `doc_id`.
    fn remember_packed(&mut self, doc_id: u64, params: &Value, reply: &Value) {
        let packed = {
            let s = lock(&self.session);
            let doc = s.doc_index(doc_id).map(|i| &s.docs[i].document);
            doc.ok()
                .and_then(|doc| shape_preview::Packed::of(doc, params, reply))
        };
        let all = &mut self.ui.prepare.packed_by_shape;
        match packed {
            Some(packed) => all.insert(doc_id, packed),
            None => all.remove(&doc_id),
        };
    }

    /// Queues a long command and runs what is ready (see [`long`]).
    fn run_long(&mut self, job: long::LongJob) {
        self.long.push(job);
        self.pump_long();
    }

    /// Starts the next long command and takes the ones that finished.
    /// Every frame calls it.
    pub fn pump_long(&mut self) {
        let deadline = self.frame_deadline();
        while let Some((mut job, result)) = self.long.poll(&self.session, deadline) {
            let rest = job.take_rest(&result);
            self.finish_long(job, result);
            if !rest.is_empty() {
                // It was dropped before all that waits by now was asked for.
                self.long.hold();
                self.drop_rest(rest);
                self.long.release();
            }
        }
    }

    /// What follows a long command, as it followed the command when it ran
    /// under the lock.
    fn finish_long(&mut self, job: long::LongJob, result: Result<Value, CommandError>) {
        let command = job.command();
        // A recovered copy that did not open: another window may have
        // taken it, or it went back to its folder. The list shows what is
        // there now.
        if let (long::Work::Recover { recovered, .. }, Err(e)) = (&job.work, &result) {
            let name = recovered.entry.name.clone();
            home::refresh_recovered(self);
            match e {
                CommandError::NotFound(_) => self.toast(Toast::info(home::recovered_gone(&name))),
                other => self.toast(Toast::error(person_text(other))),
            }
            return;
        }
        // A file changed since the window asked about it.
        if let (
            long::Then::ImportToPrepare {
                again: Some(again), ..
            },
            Err(e),
        ) = (&job.then, &result)
            && *e == flatcraft_engine::unlocked::files_changed()
        {
            self.ask_again(again.clone());
            return;
        }
        // The files that could not even be looked at are said also when the
        // others do not come in.
        if let (long::Then::ImportToPrepare { failed, .. }, Err(_)) = (&job.then, &result)
            && let Some(toast) =
                import_ask::said::failed_notice(&import_ask::with_failed(json!({}), failed))
        {
            self.toast(toast);
        }
        let v = match result {
            Err(e) if e == flatcraft_engine::unlocked::not_active() => {
                self.toast(Toast::warning(flatcraft_engine::unlocked::NOT_ACTIVE));
                return;
            }
            Err(e) if e == flatcraft_engine::unlocked::closed(command) => {
                self.toast(Toast::warning(person_text(&e)));
                return;
            }
            // A failed write of a file the person picked: plain words with
            // only the file name, no folder path and no OS error code.
            Err(e)
                if let long::Then::Export(path) | long::Then::DebugReport(path) = &job.then
                    && let Some(why) = write_failed(path, &e) =>
            {
                let name = display_name(path);
                self.toast(Toast::error(match job.then {
                    long::Then::DebugReport(_) => {
                        format!("Cannot save the debug report {name}: {why}.")
                    }
                    _ => format!("Cannot export {name}: {why}."),
                }));
                return;
            }
            // The project file went after the last look at it.
            Err(CommandError::NotFound(_)) if matches!(job.then, long::Then::MakeAgain { .. }) => {
                self.toast(Toast::error(jobs::again::FILE_GONE));
                return;
            }
            // The drawing named its unit as it was looked at: ask now. The
            // sentence is for agents.
            Err(CommandError::UnitMissing { .. }) if let Some(path) = job.work.imports() => {
                let target = match (&job.work, &job.then) {
                    (
                        long::Work::Command {
                            doc_id: Some(id), ..
                        },
                        long::Then::Command { .. },
                    ) => import_ask::Target::Doc(*id),
                    (
                        long::Work::Command {
                            doc_id: Some(id), ..
                        },
                        _,
                    ) => import_ask::Target::Dropped(*id),
                    _ => self.drop_target(),
                };
                self.import_into(target, vec![path.to_path_buf()]);
                return;
            }
            // A file that cannot be imported: plain words with only its
            // name. The path is in the notice's card.
            Err(e) if let Some(path) = job.work.imports() => {
                self.toast(unreadable(path, &e.to_string()).with_reveal(path.to_path_buf()));
                return;
            }
            Err(e) => {
                self.toast(Toast::error(person_text(&e)));
                return;
            }
            Ok(v) => v,
        };
        // The test cut card of a send's material folds once it went
        // through, also when it landed in another tab.
        if let Some(doc_id) = job.work.send() {
            self.ui.cut.sent_at = Some((doc_id, (self.clock)()));
        }
        // The document the result landed in (the engine says so), which
        // is not the active one when the person switched tabs meanwhile.
        let active = lock(&self.session).doc().id();
        let landed = v["doc_id"].as_u64();
        if let long::Work::Command {
            doc_id: Some(doc_id),
            command: "arrange.auto",
            params,
        } = &job.work
        {
            self.remember_packed(*doc_id, params, &v);
        }
        match job.then {
            long::Then::Command { doc_id } => match landed.or(doc_id) {
                Some(d) if d != active => self.landed_elsewhere(command, d, &v),
                _ => self.after_command(command, &v),
            },
            long::Then::ImportToPrepare {
                failed,
                from,
                again,
            } => {
                // Closed since the files landed: there is nothing to arrange
                // and nothing to say about it.
                if landed.is_some_and(|d| self.is_closed(d)) {
                    return;
                }
                let mut v = match failed.as_slice() {
                    [] => v,
                    failed => import_ask::with_failed(v, failed),
                };
                let not_checked = import_ask::said::take_not_checked(&mut v);
                let unasked = import_ask::take_unasked(&mut v);
                if let Some(d) = landed {
                    self.arrange_imported(d, &mut v);
                }
                match landed {
                    _ if !unasked.is_empty() && import_ask::says_nothing(&v) => {}
                    Some(d) if d != active => self.landed_elsewhere(command, d, &v),
                    _ => {
                        self.after_command(command, &v);
                        // A long import: whoever went on meanwhile stays.
                        if self.ui.workspace == from {
                            self.ui.workspace = Workspace::Layout;
                        }
                    }
                }
                if not_checked {
                    self.toast(Toast::warning(flatcraft_engine::unlocked::NOT_CHECKED));
                }
                // A project made for this import stays known as that, so
                // Cancel does not leave it behind empty.
                let target = match again.map(|a| a.target) {
                    Some(made @ import_ask::Target::FromHome { .. }) => made,
                    _ => import_ask::Target::Dropped(landed.unwrap_or(active)),
                };
                self.import_into(target, unasked);
            }
            long::Then::Export(path) => self.exported(&path, &v),
            long::Then::DebugReport(path) => self.debug_report_saved(&path, &v),
            long::Then::Open { path, replaces } => {
                self.opened(&path, &v);
                if let Some(old) = replaces {
                    let found = std::path::absolute(&path).unwrap_or(path);
                    if found != old {
                        self.remove_recent(&old);
                    }
                }
            }
            long::Then::MakeAgain { path, entry, after } => {
                let landed = match &job.work {
                    long::Work::Design { landed, .. } => landed.take(),
                    _ => None,
                };
                self.design_landed(&path, &entry, after, landed, &v);
            }
            long::Then::Sample => {
                for w in v["warnings"].as_array().into_iter().flatten() {
                    if let Some(w) = w.as_str() {
                        self.toast(Toast::warning(w.to_string()));
                    }
                }
                self.ui.workspace = Workspace::Layout;
            }
            long::Then::Recovered => self.recovered(&job.work, &v),
        }
    }

    /// Puts the files of an import of several next to each other, as an undo
    /// step of its own, so the places the files gave stay one Undo away.
    /// The reply `v` then reports the new places, and says at which revision
    /// under `arranged` when something moved. Fewer than two files are a
    /// single import and stay.
    /// Pages come arranged already, in one step with their import.
    fn arrange_imported(&mut self, doc_id: u64, v: &mut Value) {
        if let Some(moved) = v["own_places"].as_array().map(|m| !m.is_empty()) {
            if moved {
                v["arranged"] = v["revision"].clone();
            }
            return;
        }
        let Some(ids) = v["imported"].as_array().filter(|ids| ids.len() > 1) else {
            return;
        };
        let params = json!({ "ids": ids });
        let (moved, done) = {
            let mut s = lock(&self.session);
            let revision = |s: &Session| s.doc_index(doc_id).ok().map(|i| s.docs[i].revision());
            let before = revision(&s);
            let done = s.execute_in(doc_id, "arrange.side_by_side", params, Origin::User);
            (revision(&s).filter(|_| before != revision(&s)), done)
        };
        match done {
            Ok(done) => {
                if let (Ok(mut report), Ok(mut now)) = (
                    serde_json::from_value::<flatcraft_engine::report::Report>(v["report"].clone()),
                    serde_json::from_value::<flatcraft_engine::report::Report>(
                        done["report"].clone(),
                    ),
                ) {
                    report.issues.retain(|i| i.code.import_only());
                    report.issues.append(&mut now.issues);
                    v["report"] = report.to_json();
                }
                if let Some(revision) = moved {
                    v["arranged"] = revision.into();
                }
            }
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// A long command landed in the document `doc_id`, which is not the
    /// active one now: its report card waits for that tab (it shows when
    /// the tab becomes active), and a toast names where it went, with the
    /// files that failed and how many warnings there are. Nothing touches
    /// the active document.
    fn landed_elsewhere(&mut self, command: &str, doc_id: u64, v: &Value) {
        let name = self.doc_name(doc_id);
        // A send to the simulator of a tab no longer active: its job's
        // run is kept, and the notice shows it in Jobs.
        if command == "job.send" && v["simulated"].as_bool() == Some(true) {
            let mut toast = Toast::info(simulated_in(&name));
            if let Some(id) = v["job_id"].as_u64() {
                let id = flatcraft_engine::jobs::JobId(id);
                let run = valid_sim(&lock(&self.session), doc_id);
                self.keep_sent_run(id, run);
                toast = toast.with_action(toasts::ToastAction::ShowJob(id));
            }
            self.toast(toast);
            return;
        }
        // Closed since: the notice would name a project that is not there.
        if self.is_closed(doc_id) {
            return;
        }
        if command == "object.split_by_colour" {
            self.split_done(doc_id, v, Some(&name));
            return;
        }
        let count = |n: usize, one: &str, many: &str| {
            if n == 1 {
                format!("1 {one}")
            } else {
                format!("{n} {many}")
            }
        };
        let failed = import_ask::said::failed_names(v);
        let warnings = v["warnings"].as_array().map_or(0, Vec::len);
        let mut text = match command {
            "object.import" | "object.import_svg" => match v["imported"].as_array() {
                Some(ids) if ids.is_empty() => format!("Nothing was imported into {name}."),
                Some(_) => format!("Imported {} into {name}.", import_ask::said::came(v)),
                None => format!("Imported into {name}."),
            },
            "object.paste_data" => format!("Pasted into {name}."),
            "object.retrace" => format!("Traced the picture in {name}."),
            "object.reload" => format!("Read the files again in {name}."),
            "object.relink" => format!("Linked the file in {name}."),
            _ => format!("Done in {name}."),
        };
        if !failed.is_empty() {
            text.push_str(&format!(
                " {} could not be imported: {}.",
                import_ask::said::failed_amount(v),
                failed.join(", ")
            ));
        }
        if let Some(left_out) = import_ask::said::left_out(v) {
            text.push_str(&format!(" {}", left_out.replace('\n', " ")));
        } else if warnings > 0 {
            text.push_str(&format!(" {}.", count(warnings, "warning", "warnings")));
        }
        // The card waits for its tab.
        let title = match v["imported"].as_array() {
            Some(_) => Some(format!("Imported {}", import_ask::said::came(v))),
            None if command == "object.import" || command == "object.import_svg" => {
                let id = v["id"].as_u64();
                let s = lock(&self.session);
                let object = s.doc_index(doc_id).ok().and_then(|i| {
                    id.and_then(|id| {
                        s.docs[i]
                            .document
                            .get(flatcraft_core::document::ObjectId(id))
                            .map(|o| o.name.clone())
                    })
                });
                Some(format!("Imported '{}'", object.unwrap_or_default()))
            }
            None if command == "object.paste_data" => Some(clipboard::paste_card_title(
                v["name"].as_str().unwrap_or_default(),
            )),
            None => None,
        };
        if let Some(card) = title.and_then(|t| report::ImportCard::from_result(doc_id, t, v)) {
            // A clean import keeps the issues of the document's card and
            // adds Place beside to it.
            let p = &mut self.ui.prepare;
            let old = p
                .waiting_reports
                .remove(&doc_id)
                .or_else(|| p.report.take_if(|c| c.doc_id == doc_id));
            let card = match old {
                Some(old) if card.all().is_empty() && !old.all().is_empty() => {
                    old.with_beside_of(card)
                }
                _ => card,
            };
            p.waiting_reports.insert(doc_id, card);
        }
        let toast = if failed.is_empty() {
            Toast::info(text)
        } else {
            Toast::warning(text)
        };
        let later = "The report shows when you open its tab.";
        self.toast(match v["arranged"].as_u64() {
            Some(revision) => toast
                .with_detail(format!("{later} {}", import_ask::said::kinds(v).ask()))
                .with_action(toasts::ToastAction::OwnPlaces {
                    doc_id,
                    revision,
                    after: Some(later.into()),
                    asked: None,
                    split: None,
                    back: own_places(v),
                    came: import_ask::said::kinds(v),
                }),
            None => toast.with_detail(later),
        });
        self.shape_resets(command, doc_id, v);
    }

    /// Asks for a check of the selected objects for the object
    /// inspector's Hints when the document, the profiles or the selection
    /// changed. The input is taken under the lock; the check runs on the
    /// hints worker (`inspector::object::Hints`), never in this frame.
    fn ask_object_hints(&mut self, ctx: &egui::Context, snap: &prepare::Snapshot) {
        let input = match (&snap.plotter, &snap.material) {
            (Some(plotter), Some(material)) => {
                let s = lock(&self.session);
                let st = s.doc();
                if st.id() != snap.doc_id || st.revision() != snap.doc_rev {
                    // Changed since the snapshot: the next frame asks.
                    return;
                }
                Some(
                    // The hints plan nothing: no sheet to read.
                    flatcraft_engine::job::JobInput::from_parts_on(
                        &st.document,
                        s.plotter_of_step(
                            st.document.job.primary(),
                            plotter,
                            snap.goes.machine.as_ref(),
                        ),
                        material,
                        Some(&Default::default()),
                    )
                    .with_seed(st.cached_cut_geometry())
                    .in_job_on(&s.plotter_of_job(
                        &st.document,
                        plotter,
                        snap.goes.machine.as_ref(),
                    )),
                )
            }
            _ => None,
        };
        let input = input.map(|input| flatcraft_engine::job::JobInput {
            earlier: snap.earlier.found().map(|f| (*f).clone()),
            ..input
        });
        self.ui.prepare.object_hints.ask(ctx, snap, input);
    }

    /// Asks the bridge preview's worker for the waste of the snapshot's
    /// document, built from the document as it is (seeded with its cut
    /// geometry cache). Nothing without a plotter and a material, and
    /// nothing when the document changed since the snapshot: the next
    /// frame asks.
    fn ask_bridge_waste(&mut self, ctx: &egui::Context, snap: &prepare::Snapshot) {
        let (Some(plotter), Some(material)) = (&snap.plotter, &snap.material) else {
            return;
        };
        let input = {
            let s = lock(&self.session);
            let st = s.doc();
            if st.id() != snap.doc_id || st.revision() != snap.doc_rev {
                return;
            }
            flatcraft_engine::job::JobInput::from_parts_on(
                &st.document,
                s.plotter_of_step(
                    st.document.job.primary(),
                    plotter,
                    snap.goes.machine.as_ref(),
                ),
                material,
                Some(&Default::default()),
            )
            .with_seed(st.cached_cut_geometry())
        };
        self.ui.prepare.bridge_preview.ask_waste(ctx, snap, input);
    }

    /// Opens the stencil hint card (`floating_islands`) for the Stencil
    /// objects with inner parts on a material without a backing sheet,
    /// once per object and material: after a keep mode or a material
    /// changed.
    fn stencil_hint(&mut self, doc_id: u64) {
        self.stencil_ask(doc_id, false);
    }

    /// Asks the stencil worker for a whole check of document `doc_id`:
    /// for the stencil hint, or with `fixes_only` for the fixes of the
    /// card that shows (see `ImportCard::take_fixes`).
    fn stencil_ask(&mut self, doc_id: u64, fixes_only: bool) {
        // The input is taken under the lock; the check (it builds the cut
        // geometry) runs on the stencil worker, never in a frame, and
        // `stencil_found` shows what it found.
        let ask = {
            let s = lock(&self.session);
            let Ok(index) = s.doc_index(doc_id) else {
                return;
            };
            let st = &s.docs[index];
            let job = &st.document.job;
            match (
                s.design_plotter(doc_id),
                s.resolve_step(&st.document, job.primary()),
            ) {
                (Ok(p), Ok(m)) => Some(stencil_check::StencilAsk {
                    doc_id,
                    revision: st.revision(),
                    material: job.primary().material_id.clone(),
                    input: flatcraft_engine::job::JobInput::from_parts_on(
                        &st.document,
                        s.plotter_of_step(job.primary(), &p, None),
                        &m,
                        Some(&Default::default()),
                    )
                    .with_seed(st.cached_cut_geometry()),
                    fixes_only,
                }),
                _ => None,
            }
        };
        if let Some(ask) = ask {
            self.ui.prepare.stencil_check.ask(ask);
        }
    }

    /// Shows the stencil hint card for the objects a finished stencil
    /// check found, unless the hint was given for them already. A check of
    /// a document that changed since is not shown but asked again with the
    /// document as it is now (seeded with its cache), so the card is never
    /// stale and never lost; one of a closed document is dropped.
    fn stencil_found(
        &mut self,
        ask: &stencil_check::StencilAsk,
        found: flatcraft_engine::report::Report,
    ) {
        let doc_id = ask.doc_id;
        let current = {
            let s = lock(&self.session);
            s.offer_cut_geometry(doc_id, ask.revision, &ask.input);
            s.doc_index(doc_id)
                .ok()
                .map(|i| s.docs[i].revision() == ask.revision)
        };
        match current {
            None => return,
            Some(false) => {
                self.stencil_ask(doc_id, ask.fixes_only);
                return;
            }
            Some(true) => {}
        }
        if let Some(card) = &mut self.ui.prepare.report
            && card.doc_id == doc_id
        {
            card.take_fixes(&found.issues);
        }
        if ask.fixes_only {
            return;
        }
        let material = ask.material.clone();
        let issues: Vec<_> = found
            .issues
            .into_iter()
            .filter(|i| i.code == flatcraft_engine::report::Code::FloatingIslands && !i.hidden)
            .collect();
        let ids: Vec<u64> = issues.iter().flat_map(|i| i.object_ids.clone()).collect();
        let p = &mut self.ui.prepare;
        let key = |id: u64| (doc_id, id, material.clone());
        if ids.iter().all(|id| p.stencil_told.contains(&key(*id))) {
            return;
        }
        p.stencil_told.extend(ids.iter().map(|id| key(*id)));
        // A Pieces object with a piece inside a hole has a part that
        // falls out too: the title names the keep modes it found.
        use flatcraft_core::document::KeepMode;
        let keeps: Vec<KeepMode> = ask
            .input
            .objects
            .iter()
            .filter(|o| ids.contains(&o.id.0))
            .map(|o| o.keep)
            .collect();
        let title = if keeps.iter().all(|k| *k == KeepMode::Pieces) {
            "Keep is Pieces"
        } else if keeps.iter().all(|k| *k == KeepMode::Stencil) {
            "Keep is Stencil"
        } else {
            "Keep is Stencil or Pieces"
        };
        let result = serde_json::json!({
            "ids": ids,
            "report": flatcraft_engine::report::Report { shapes: found.shapes, issues }.to_json(),
        });
        p.report = report::ImportCard::from_result(doc_id, title.into(), &result)
            .map(|c| c.with_header("Parts that fall out"));
    }

    /// What follows `job.set_material` on `doc_id`: when values set by hand
    /// went with the old material, a notice says so with an Undo, and this
    /// returns true. `revision`: of the document right after the command,
    /// read under its lock; `None`: the one it has now.
    fn material_is_set(&mut self, doc_id: u64, result: &Value, revision: Option<u64>) -> bool {
        self.stencil_hint(doc_id);
        let cleared: Vec<&str> = result["cleared_overrides"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if cleared.is_empty() {
            return false;
        }
        // The revision of the document the material was set on, which need
        // not be the active one.
        let (revision, name) = {
            let s = lock(&self.session);
            let id = result["material_id"].as_str().unwrap_or_default();
            let name = s
                .materials
                .data
                .material_ref(id)
                .map_or_else(|| id.to_string(), |m| m.display_name());
            let now = || s.doc_index(doc_id).ok().map(|i| s.docs[i].revision());
            (revision.or_else(now), name)
        };
        let toast = Toast::info(materials::material_toast(&cleared, &name));
        self.toast(match revision {
            Some(revision) => toast.with_action(toasts::ToastAction::Undo {
                doc_id,
                revision,
                card: toasts::UNDO_MATERIAL_CARD,
            }),
            None => toast,
        });
        true
    }

    /// Updates what Layout shows after a command ran.
    fn after_command(&mut self, command: &str, result: &Value) {
        // A click on the selection (again) tries a check that could not
        // start once more.
        if command == "object.select" {
            self.ui.prepare.object_hints.forget_failure();
        }
        let doc_id = lock(&self.session).doc().id();
        let ids = |v: &Value| -> Vec<u64> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .collect()
        };
        let warnings: Vec<String> = result["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|w| w.as_str().map(str::to_string))
            .collect();
        self.became_plain(doc_id, result);
        let p = &mut self.ui.prepare;
        match command {
            // The text the person started typing exists now.
            "object.text" => text_edit::made(p, doc_id, result),
            flatcraft_engine::earlier::around::PLACE => self.placed_next(doc_id, result),
            "object.import" if result.get("imported").is_some() => {
                // Several files: their report, and one toast that names
                // the files that could not be imported.
                let title = format!("Imported {}", import_ask::said::came(result));
                p.report = report::ImportCard::from_result(doc_id, title, result);
                let failure = import_ask::said::failed_notice(result);
                // One notice: the files that moved, and those that failed.
                match result["arranged"].as_u64() {
                    Some(revision) => {
                        self.toast(arranged_notice(doc_id, revision, result, failure));
                    }
                    None => {
                        if let Some(failure) = failure {
                            self.toast(failure);
                        }
                    }
                }
                // Pages with nothing on them. When they were all, nothing
                // else says that the import is over.
                if let Some(left_out) = import_ask::said::left_out(result) {
                    let nothing = result["imported"].as_array().is_some_and(Vec::is_empty);
                    self.toast(match nothing {
                        true => Toast::warning("Nothing was imported.").with_detail(left_out),
                        false => Toast::warning(left_out),
                    });
                }
            }
            "object.import" => {
                // The report card says what the warnings say, and more.
                let name = result["id"]
                    .as_u64()
                    .and_then(|id| {
                        lock(&self.session)
                            .doc()
                            .document
                            .get(flatcraft_core::document::ObjectId(id))
                            .map(|o| o.name.clone())
                    })
                    .unwrap_or_default();
                p.report =
                    report::ImportCard::from_result(doc_id, format!("Imported '{name}'"), result);
            }
            // A paste from another app: its card, as after an import.
            "object.paste_data" => {
                let name = result["name"].as_str().unwrap_or_default();
                p.report = report::ImportCard::from_result(
                    doc_id,
                    clipboard::paste_card_title(name),
                    result,
                );
            }
            "object.set_keep" => self.stencil_hint(doc_id),
            "job.set_material" => {
                self.material_is_set(doc_id, result, None);
            }
            "object.reload" => {
                let done: Vec<u64> = [&result["reloaded"], &result["unchanged"]]
                    .into_iter()
                    .flat_map(ids)
                    .collect();
                let reloaded = ids(&result["reloaded"]);
                report::read_again(&mut p.report, doc_id, &reloaded, result);
                p.sources.changed.retain(|i| !done.contains(i));
                for id in ids(&result["missing"]) {
                    p.sources.changed.retain(|i| *i != id);
                    if !p.sources.missing.contains(&id) {
                        p.sources.missing.push(id);
                    }
                }
                for w in warnings {
                    self.toast(Toast::warning(w));
                }
            }
            "object.relink" => {
                let done: Vec<u64> = [&result["reloaded"], &result["unchanged"]]
                    .into_iter()
                    .flat_map(ids)
                    .collect();
                let reloaded = ids(&result["reloaded"]);
                report::read_again(&mut p.report, doc_id, &reloaded, result);
                p.sources.forget(&done);
                p.sources.also_found = result["also_found"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|f| Some((f["id"].as_u64()?, PathBuf::from(f["path"].as_str()?))))
                    .collect();
                for w in warnings {
                    self.toast(Toast::warning(w));
                }
                for f in result["failed"].as_array().into_iter().flatten() {
                    if let Some(e) = f["reason"].as_str() {
                        self.toast(Toast::error(e.to_string()));
                    }
                }
            }
            "job.send" => self.sent(result, None),
            "object.break_apart" => {
                // One object broken: its new group is entered, so a click
                // picks a part (the engine selected the parts). Several:
                // the new groups stay selected, none entered.
                let broken = result["broken"].as_array().map_or(&[][..], Vec::as_slice);
                let group = broken.first().and_then(|b| b["group"].as_u64());
                let name = group
                    .and_then(|g| {
                        let s = lock(&self.session);
                        let tree = s.doc().document.tree();
                        tree.group(flatcraft_core::document::ObjectId(g))
                            .map(|n| n.name.clone())
                    })
                    .unwrap_or_default();
                p.entered = match (broken.len(), group) {
                    (1, Some(g)) => Some((doc_id, g)),
                    _ => None,
                };
                // A broken text says so first (the reply's note).
                let notice = inside::break_notice(result, &name);
                let text = match result["note"].as_str() {
                    Some(note) => format!("{note} {notice}"),
                    None => notice,
                };
                self.toast(Toast::info(text));
            }
            "object.split_by_colour" => {
                p.all_steps_shown = true;
                p.all_steps_flipped_by = None;
                self.split_done(doc_id, result, None);
            }
            "object.unlink" => p.sources.forget(&ids(&result["ids"])),
            "object.delete" | "object.cut" => p.sources.forget(&ids(&result["deleted"])),
            "object.paste" => self.pasted(doc_id, result),
            _ => {}
        }
        self.shape_resets(command, doc_id, result);
    }

    /// A colour split of document `doc_id` was asked for: the way back to
    /// the files' places that is still good remembers it.
    fn split_asked(&mut self, doc_id: u64, params: &Value) {
        let current = {
            let s = lock(&self.session);
            s.doc_index(doc_id).ok().map(|i| s.docs[i].revision())
        };
        for t in &mut self.ui.toasts {
            if let Some(toasts::ToastAction::OwnPlaces {
                doc_id: d,
                revision,
                asked,
                split: None,
                ..
            }) = &mut t.action
                && *d == doc_id
                && current == Some(*revision)
            {
                *asked = Some(params.clone());
            }
        }
    }

    /// The colour split that was asked for has landed. When it is the only
    /// change since, the way back to the files' places stays.
    fn split_landed(&mut self, doc_id: u64, landed: Option<u64>, now: Option<u64>) {
        for t in &mut self.ui.toasts {
            if let Some(toasts::ToastAction::OwnPlaces {
                doc_id: d,
                revision,
                asked,
                split,
                ..
            }) = &mut t.action
                && *d == doc_id
                && landed == Some(*revision + 1)
                && let Some(now) = now
                && let Some(params) = asked.take()
            {
                *revision = now;
                *split = Some(params);
            }
        }
    }

    /// After Split by colour in document `doc_id`: every step that got a
    /// part shows, and a toast counts the steps, with an Undo while nothing
    /// else changed since the split landed. `elsewhere` is the name of a document that is not the
    /// active one: Undo works on the active one only.
    fn split_done(&mut self, doc_id: u64, result: &Value, elsewhere: Option<&str>) {
        let revision = {
            let mut s = lock(&self.session);
            let now = |s: &Session| s.doc_index(doc_id).ok().map(|i| s.docs[i].revision());
            // An agent may have changed the document since the split landed.
            let alone = result["revision"]
                .as_u64()
                .is_some_and(|r| now(&s) == Some(r));
            let hidden: Vec<u64> = s.doc_index(doc_id).map_or_else(
                |_| Vec::new(),
                |i| {
                    let hidden = &s.docs[i].document.step_view.hidden;
                    result["steps"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|step| step["id"].as_u64())
                        .filter(|id| hidden.iter().any(|h| u64::from(h.0) == *id))
                        .collect()
                },
            );
            for id in hidden {
                // The step is there: the split has just named it.
                let show = json!({ "id": id, "hidden": false });
                let _ = s.execute_in(doc_id, "steps.show", show, Origin::User);
            }
            let now = now(&s).filter(|_| alone);
            drop(s);
            self.split_landed(doc_id, result["revision"].as_u64(), now);
            now
        };
        let text = inside::split_notice(result);
        let mut toast = Toast::info(match elsewhere {
            Some(name) => format!("{name}: {text}"),
            None => text,
        });
        // A hint stays until it is closed, also once the Undo is gone.
        if let Some(note) = result["note"].as_str() {
            toast = toast.with_detail(note).sticky();
        }
        if let (Some(revision), None) = (revision, elsewhere) {
            toast = toast.with_action(toasts::ToastAction::Undo {
                doc_id,
                revision,
                card: toasts::UNDO_SPLIT_CARD,
            });
        }
        self.toast(toast);
    }

    /// After a paste into document `doc_id`: a toast that says how many
    /// objects came in (and how to get to them when they landed outside
    /// the view), with an Undo while nothing else changed.
    fn pasted(&mut self, doc_id: u64, result: &Value) {
        let n = result["objects"].as_array().map_or(0, Vec::len);
        let b = &result["bounds_mm"];
        let unit_ids: Vec<u64> = result["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        let (revision, mat, arranged, hidden, guide) = {
            let s = lock(&self.session);
            let revision = s.doc_index(doc_id).ok().map(|i| s.docs[i].revision());
            let job = &s.doc().document.job;
            // Of the preset the machine it goes to cuts it with, also while
            // that has a bad value.
            let plan = s.plan_plotter().ok();
            // Beside a roll that is only a guide Zoom to fit reaches too.
            let guide =
                (plan.as_ref()).is_some_and(|p| flatcraft_engine::start::only_size_counts(p, job));
            let shown = plan.or_else(|| {
                let preset = s.goes_to(s.doc().id()).preset;
                s.profiles.plotter_to_show(&preset).ok()
            });
            let mat = shown.and_then(|p| {
                flatcraft_engine::commands::effective_media(&p, job)
                    .ok()
                    .map(|(m, _)| prepare::media_rect(m))
            });
            // Pasted into an Auto-arrange group, the group placed them after
            // `bounds_mm` was taken: no claim about where they are.
            let tree = s.doc().document.tree();
            let arranged = unit_ids.iter().any(|id| {
                tree.auto_of(flatcraft_core::document::ObjectId(*id))
                    .is_some()
            });
            // Arrange once leaves hidden objects where they are.
            let doc = &s.doc().document;
            let hidden = result["objects"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .filter_map(|id| doc.get(flatcraft_core::document::ObjectId(id)))
                .all(|o| !o.visible);
            (revision, mat, arranged, hidden, guide)
        };
        let p = &self.ui.prepare;
        let landed = match ["x0", "y0", "x1", "y1"].map(|k| b[k].as_f64()) {
            // Before the canvas has drawn there is no view to compare with.
            [Some(x0), Some(y0), Some(x1), Some(y1)]
                if p.canvas_rect.is_positive() && !arranged =>
            {
                let pasted = kurbo::Rect::new(x0, y0, x1, y1);
                let min = p.view.screen_to_mm(p.canvas_rect.min);
                let max = p.view.screen_to_mm(p.canvas_rect.max);
                let meets = |r: kurbo::Rect| {
                    pasted.x1 >= r.x0 && pasted.x0 <= r.x1 && pasted.y1 >= r.y0 && pasted.y0 <= r.y1
                };
                if meets(kurbo::Rect::from_points(min, max)) {
                    clipboard::Landed::InView
                } else {
                    match mat {
                        Some(m) if meets(m) || guide && !hidden => clipboard::Landed::OffView,
                        Some(_) if hidden => clipboard::Landed::OffMatHidden,
                        Some(_) => clipboard::Landed::OffMat,
                        None => clipboard::Landed::InView,
                    }
                }
            }
            _ => clipboard::Landed::InView,
        };
        let toast = Toast::info(clipboard::pasted_text(n, landed));
        self.toast(match revision {
            Some(revision) => toast.with_action(toasts::ToastAction::Undo {
                doc_id,
                revision,
                card: toasts::UNDO_PASTE_CARD,
            }),
            None => toast,
        });
    }

    /// A reply that lists projections that became plain objects (their
    /// original was deleted, or moved into their step): one notice that
    /// counts them, with an Undo while nothing else changed.
    fn became_plain(&mut self, doc_id: u64, result: &Value) {
        let n = result[flatcraft_engine::projection::BECAME_PLAIN_KEY]
            .as_array()
            .map_or(0, Vec::len);
        if n == 0 {
            return;
        }
        let revision = {
            let s = lock(&self.session);
            s.doc_index(doc_id).ok().map(|i| s.docs[i].revision())
        };
        let toast = Toast::info(flatcraft_engine::projection::became_plain_text(n));
        self.toast(match revision {
            Some(revision) => toast.with_action(toasts::ToastAction::Undo {
                doc_id,
                revision,
                card: toasts::UNDO_PLAIN_CARD,
            }),
            None => toast,
        });
    }

    /// After a retrace, reload or relink of document `doc_id`: the notes
    /// of the objects it gave a new base go, and when it reset shape edits
    /// (`shape_edits_reset`), a note for the Hints of each object. The
    /// Hints notes are for shape resets only: a reset line style gets
    /// none. After any command that reset shape edits or line styles
    /// (`line_styles_reset`): one notice for the command, which says both
    /// and stays until closed, with an Undo while nothing else changed.
    /// Linked copies share their edits and styles, so the reply lists each
    /// member with the same reset: the notice counts a group once.
    fn shape_resets(&mut self, command: &str, doc_id: u64, result: &Value) {
        let from_file = match command {
            "object.retrace" => Some(false),
            "object.reload" | "object.relink" => Some(true),
            _ => None,
        };
        let entries = |key: &str| -> Vec<(u64, usize)> {
            result[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|e| {
                    Some((
                        e["id"].as_u64()?,
                        usize::try_from(e["reset"].as_u64()?).ok()?,
                    ))
                })
                .collect()
        };
        let shapes = match from_file {
            Some(_) => entries(flatcraft_engine::shapes::RESET_KEY),
            None => Vec::new(),
        };
        let lines = entries(flatcraft_engine::line_styles::LINE_RESET_KEY);
        if from_file.is_some() {
            let touched: Vec<u64> = [&result["reloaded"], &result["unchanged"]]
                .into_iter()
                .filter_map(Value::as_array)
                .flatten()
                .chain(std::iter::once(&result["id"]))
                .filter_map(Value::as_u64)
                .chain(shapes.iter().map(|(id, _)| *id))
                .collect();
            self.ui
                .prepare
                .resets
                .retain(|n| n.doc_id != doc_id || !touched.contains(&n.id));
        }
        if shapes.is_empty() && lines.is_empty() {
            return;
        }
        let (revision, notes, n_shapes, n_lines) = {
            let s = lock(&self.session);
            let Ok(i) = s.doc_index(doc_id) else {
                return;
            };
            let st = &s.docs[i];
            // A group of linked copies counts once.
            let count = |entries: &[(u64, usize)]| {
                let mut counted = std::collections::HashSet::new();
                let mut n = 0;
                for (id, reset) in entries {
                    let o = st.document.get(flatcraft_core::document::ObjectId(*id));
                    let unit = match o.and_then(|o| o.link_group) {
                        Some(g) => (true, g.0),
                        None => (false, *id),
                    };
                    if counted.insert(unit) {
                        n += reset;
                    }
                }
                n
            };
            let notes: Vec<prepare::ResetNote> = shapes
                .iter()
                .filter_map(|(id, reset)| {
                    let o = st.document.get(flatcraft_core::document::ObjectId(*id))?;
                    Some(prepare::ResetNote {
                        doc_id,
                        id: *id,
                        n: *reset,
                        from_file: from_file.unwrap_or_default(),
                        geometry: o.geometry.clone(),
                    })
                })
                .collect();
            // The Undo is for this command alone: a result that landed off
            // the lock says at which revision.
            let revision = result["revision"].as_u64().unwrap_or(st.revision());
            (revision, notes, count(&shapes), count(&lines))
        };
        self.ui.prepare.resets.extend(notes);
        let shape_text = from_file
            .filter(|_| n_shapes > 0)
            .map(|f| inside::reset_notice(n_shapes, f));
        let line_text = (n_lines > 0).then(|| inside::line_reset_notice(n_lines));
        let (text, card) = match (shape_text, line_text) {
            (Some(a), Some(b)) => (format!("{a} {b}"), toasts::UNDO_BOTH_RESET_CARD),
            (Some(a), None) => (a, toasts::UNDO_RESET_CARD),
            (None, Some(b)) => (b, toasts::UNDO_LINE_RESET_CARD),
            (None, None) => return,
        };
        self.toast(
            Toast::warning(text)
                .sticky()
                .with_action(toasts::ToastAction::Undo {
                    doc_id,
                    revision,
                    card,
                }),
        );
    }

    /// Keeps the reset notes and the Undo of the reset notices current:
    /// an Undo goes once its document changed (or closed), a note once
    /// its document closed, its object is gone or its geometry changed
    /// (a change of its shapes, an undo past the reset, its next retrace
    /// or reload). Every frame calls it.
    pub fn keep_resets_current(&mut self) {
        let undoable = self.ui.toasts.iter().any(|t| {
            matches!(
                t.action,
                Some(
                    toasts::ToastAction::Undo { .. }
                        | toasts::ToastAction::OwnPlaces { .. }
                        | toasts::ToastAction::ShowHint { .. }
                )
            )
        });
        if !undoable && self.ui.prepare.resets.is_empty() {
            return;
        }
        // A split that runs has changed its document before its result is
        // taken: the button waits for it.
        let splitting = self.long.has("object.split_by_colour");
        let s = lock(&self.session);
        let doc = |doc_id: u64| s.doc_index(doc_id).ok().map(|i| &s.docs[i]);
        for t in &mut self.ui.toasts {
            if let Some(toasts::ToastAction::Undo {
                doc_id, revision, ..
            }) = t.action
                && doc(doc_id).is_none_or(|d| d.revision() != revision)
            {
                t.action = None;
            }
        }
        // The same for the way back to the files' places, and its question
        // goes with it.
        for t in &mut self.ui.toasts {
            if let Some(toasts::ToastAction::OwnPlaces {
                doc_id,
                revision,
                after,
                asked,
                ..
            }) = &t.action
                && !(splitting && asked.is_some())
                && doc(*doc_id).is_none_or(|d| d.revision() != *revision)
            {
                t.detail = after.clone();
                t.action = None;
            }
        }
        // A closed document takes the Undo of its hidden hint with it.
        for t in &mut self.ui.toasts {
            if let Some(toasts::ToastAction::ShowHint { doc_id, .. }) = t.action
                && doc(doc_id).is_none()
            {
                t.action = None;
            }
        }
        self.ui.prepare.resets.retain(|n| {
            doc(n.doc_id)
                .and_then(|d| d.document.get(flatcraft_core::document::ObjectId(n.id)))
                .is_some_and(|o| std::sync::Arc::ptr_eq(&o.geometry, &n.geometry))
        });
    }

    fn apply_one(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Run {
                doc_id,
                command,
                params,
            } => {
                self.run_on(doc_id, command, params);
            }
            Action::Earlier(ask) => self.earlier_ask(ctx, ask),
            Action::AddStep { doc_id, after } => {
                let added = self.run_on(doc_id, "steps.add", json!({ "after": after }));
                if let Some(id) = added.and_then(|v| v["id"].as_u64()) {
                    self.run_on(doc_id, "steps.show", json!({ "id": id, "active": true }));
                }
            }
            Action::NewStepWith {
                doc_id,
                after,
                ids,
                project,
            } => {
                // One undo step; a refusal adds no step.
                let added = self.run_on(
                    doc_id,
                    "steps.add",
                    json!({ "after": after, "ids": ids, "project": project }),
                );
                if let Some(id) = added.and_then(|v| v["id"].as_u64()) {
                    self.run_on(doc_id, "steps.show", json!({ "id": id, "active": true }));
                }
            }
            Action::MoveLinesToNewStep { doc_id, id, shapes } => {
                // One undo step; a refusal adds no step.
                let moved = self.run_on(
                    doc_id,
                    "shape.move_to_step",
                    json!({ "id": id, "shapes": shapes, "new_step": true }),
                );
                if let Some(step) = moved.and_then(|v| v["step"].as_u64()) {
                    self.run_on(doc_id, "steps.show", json!({ "id": step, "active": true }));
                }
            }
            Action::CopyOut { doc_id, ids, cut } => self.copy_out(doc_id, ids, cut),
            Action::PasteFromClipboard(req) => self.sysclip.read(req),
            Action::RunIn {
                doc_id,
                command,
                params,
            } => {
                let result = lock(&self.session).execute_in(doc_id, command, params, Origin::User);
                match result {
                    Err(e) => self.toast(Toast::error(person_text(&e))),
                    Ok(v) => {
                        if lock(&self.session).doc().id() == doc_id {
                            self.after_command(command, &v);
                        }
                    }
                }
            }
            Action::Import { doc_id } => {
                // An import selects what it brings: the object inside is
                // left first, also when the dialog is cancelled.
                inside::leave(&mut self.ui.prepare);
                let files = self.pick_imports();
                self.import_into(import_ask::Target::Doc(doc_id), files);
            }
            Action::GoInside {
                doc_id,
                id,
                at_mm,
                reach_mm,
            } => {
                // Only while the object is selected alone: an agent's
                // selection that landed since the double-click wins.
                let s = lock(&self.session);
                let st = s.doc();
                if st.id() == doc_id
                    && st.selection.len() == 1
                    && st
                        .selection
                        .contains(&flatcraft_core::document::ObjectId(id))
                {
                    inside::enter_at(
                        &mut self.ui.prepare,
                        &st.document,
                        doc_id,
                        id,
                        at_mm,
                        reach_mm,
                    );
                    if let Some(i) = &mut self.ui.prepare.inside {
                        i.confirmed = true;
                    }
                }
            }
            Action::TraceDialog { doc_id, id } => self.open_trace(ctx, doc_id, id),
            Action::ShowMe { doc_id, ids } => {
                if self
                    .run_on(doc_id, "object.select", json!({ "ids": ids }))
                    .is_some()
                {
                    self.ui.workspace = Workspace::Layout;
                    self.ui.prepare.center_on = Some(ids);
                }
            }
            Action::OpenAutoBridges { doc_id, ids } => {
                if self
                    .run_on(doc_id, "object.select", json!({ "ids": ids }))
                    .is_some()
                {
                    self.ui.workspace = Workspace::Layout;
                    self.ui.prepare.open_card = Some((doc_id, arrange::PanelKind::AutoBridges));
                }
            }
            Action::Dropped(paths) => {
                // Files next to each other in the drop are imported as one
                // command (one undo step); a project in between opens and
                // the files after it go into that one. The others go into
                // the document active now, whatever is active later.
                // Files that have to be asked about first hold back what
                // comes behind them, so the order stays.
                let mut files: Vec<PathBuf> = Vec::new();
                let mut paths = paths.into_iter();
                while let Some(path) = paths.next() {
                    match import_dialog::drop_kind(&path) {
                        import_dialog::DropKind::Project if files.is_empty() => {
                            self.apply_one(ctx, Action::Open(path));
                        }
                        import_dialog::DropKind::Project => {
                            let rest = std::iter::once(path).chain(paths).collect();
                            self.request_import(import_ask::Request {
                                files,
                                target: self.drop_target(),
                                rest,
                                picks: Vec::new(),
                            });
                            return;
                        }
                        import_dialog::DropKind::Import => files.push(path),
                        import_dialog::DropKind::Unsupported => {
                            self.toast(Toast::warning(import_dialog::unsupported_text(&path)));
                        }
                    }
                }
                self.import_into(self.drop_target(), files);
            }
            Action::Reconnect { doc_id, id } => {
                use flatcraft_engine::commands::sources::{FileKind, source_kind};
                let kind = {
                    let s = lock(&self.session);
                    s.doc_index(doc_id).ok().and_then(|i| {
                        s.docs[i]
                            .document
                            .get(flatcraft_core::document::ObjectId(id))
                            .map(|o| source_kind(&o.source))
                    })
                };
                let Some(kind) = kind else {
                    self.toast(Toast::error("That object is gone."));
                    return;
                };
                let name = match kind {
                    FileKind::Raster => "Image",
                    FileKind::Svg => "SVG",
                    FileKind::Pdf => "PDF or Illustrator",
                    FileKind::Dxf => "DXF",
                };
                let filters = import_dialog::import_filters(name, Some(kind));
                let req = files::FileRequest {
                    title: "Reconnect file".into(),
                    filters,
                    ..Default::default()
                };
                if let Some(path) = self.files.pick_file(&req) {
                    self.run_on(doc_id, "object.relink", json!({ "id": id, "path": path }));
                }
            }
            Action::ReconnectAll { doc_id, items } => {
                let items: Vec<Value> = items
                    .into_iter()
                    .map(|(id, path)| json!({ "id": id, "path": path }))
                    .collect();
                self.run_on(doc_id, "object.relink", json!({ "items": items }));
                self.ui.prepare.sources.also_found.clear();
            }
            Action::CheckSources => self.ui.prepare.sources.check_pending = true,
            Action::Save { doc_id } => {
                let path = {
                    let s = lock(&self.session);
                    s.doc_index(doc_id).map(|i| s.docs[i].path.is_some())
                };
                match path {
                    Ok(true) => {
                        if let Some(v) = self.save_project(json!({ "doc_id": doc_id })) {
                            self.saved(&v);
                        }
                    }
                    Ok(false) => self.apply_one(ctx, Action::SaveAs { doc_id }),
                    Err(e) => self.toast(Toast::error(person_text(&e))),
                }
            }
            Action::SaveAs { doc_id } => {
                // The dialog blocks without the lock; an agent may change the
                // active document meanwhile, so the save names `doc_id`.
                let (name, dir) = self.save_as_suggestion(doc_id);
                let req = files::FileRequest {
                    title: "Save As".into(),
                    filters: vec![files::filter("FlatCraft project", &[PROJECT_EXTENSION])],
                    file_name: Some(name),
                    directory: dir,
                };
                if let Some(path) = self.files.save_file(&req) {
                    self.apply_one(ctx, Action::SaveTo { doc_id, path });
                }
            }
            Action::SaveTo { doc_id, path } => {
                if let Some(v) = self.save_project(json!({ "doc_id": doc_id, "path": path })) {
                    self.saved(&v);
                }
            }
            Action::ExportDialog { doc_id } => {
                let has_selection = {
                    let s = lock(&self.session);
                    s.doc_index(doc_id)
                        .ok()
                        .map(|i| !s.docs[i].selection.is_empty())
                };
                match (has_selection, export_dialog::away_why(self.ui.workspace)) {
                    (Some(_), Some(why)) => self.toast(Toast::info(why)),
                    (Some(has), None) => {
                        self.ui.export = Some(export_dialog::ExportDialog::new(doc_id, has));
                    }
                    (None, _) => {}
                }
            }
            Action::Export(d) => self.export(d),
            Action::OpenDialog => {
                let req = files::FileRequest {
                    title: "Open".into(),
                    filters: vec![files::filter("FlatCraft project", &[PROJECT_EXTENSION])],
                    ..Default::default()
                };
                if let Some(path) = self.files.pick_file(&req) {
                    self.apply_one(ctx, Action::Open(path));
                }
            }
            Action::Open(path) => {
                self.open_project(&path, None);
            }
            Action::RemoveRecent(path) => self.remove_recent(&path),
            Action::OpenRecovered(i) => {
                let (Some(recovered), Some(own)) = (
                    self.ui.home.recovered.get(i).cloned(),
                    self.autosave.instance.clone(),
                ) else {
                    return;
                };
                // The row goes while it opens, so a second click never
                // opens it twice; a failed open reads the list again.
                self.ui.home.recovered.remove(i);
                self.run_long(long::LongJob {
                    work: long::Work::Recover {
                        recovered,
                        own: long::Own(own),
                    },
                    then: long::Then::Recovered,
                });
            }
            Action::DiscardRecovered(i) => {
                self.ui.home.discard = self.ui.home.recovered.get(i).cloned();
            }
            Action::DiscardRecoveredConfirmed => {
                if let Some(r) = self.ui.home.discard.take() {
                    if let Err(e) = flatcraft_engine::recovery::discard(&r) {
                        self.toast(Toast::error(format!(
                            "Cannot throw away the recovered '{}': {e}",
                            r.entry.name
                        )));
                    }
                    home::refresh_recovered(self);
                }
            }
            Action::OpenSample(id) => {
                let Some((sample, file)) = samples::file(id) else {
                    return;
                };
                self.run_long(long::LongJob {
                    work: long::Work::Sample {
                        bytes: std::sync::Arc::from(file.bytes),
                        title: sample.choice_title(file),
                    },
                    then: long::Then::Sample,
                });
            }
            Action::LocateRecent(old) => {
                let req = files::FileRequest {
                    title: format!("Locate {}", project_name(&old)),
                    filters: vec![files::filter("FlatCraft project", &[PROJECT_EXTENSION])],
                    file_name: Some(display_name(&old)),
                    ..Default::default()
                };
                if let Some(found) = self.files.pick_file(&req) {
                    self.open_project(&found, Some(old));
                }
            }
            Action::ShowOpen(doc_id, workspace) => {
                if self
                    .execute("document.switch", json!({ "doc_id": doc_id }))
                    .is_some()
                {
                    self.ui.workspace = workspace;
                }
            }
            Action::NewDocument => {
                if self.execute("document.new", json!({})).is_some() {
                    self.means_this_design();
                }
            }
            Action::NewProject => {
                self.new_project();
            }
            Action::StartWith(start) => self.start_with(ctx, start),
            Action::Switch(doc_id) => {
                // A click on the tab of the active design changes nothing in
                // it.
                let mut there = lock(&self.session).doc().id() == doc_id;
                if !there {
                    inside::leave(&mut self.ui.prepare);
                    let params = json!({ "doc_id": doc_id });
                    there = self.execute("document.switch", params).is_some();
                }
                if there {
                    self.means_this_design();
                }
            }
            Action::Close(doc_id) => {
                let words = self.words_left(doc_id) > 0;
                let result = {
                    let mut s = lock(&self.session);
                    match s.doc_index(doc_id) {
                        Ok(i) if s.docs[i].dirty => None,
                        Ok(_) if words => None,
                        _ => Some(s.execute(
                            "document.close",
                            json!({ "doc_id": doc_id }),
                            Origin::User,
                        )),
                    }
                };
                match result {
                    None => self.ui.unsaved = Some(self.close_question(doc_id)),
                    Some(Ok(_)) => self.ui.prepare.handwriting.person_closed(doc_id),
                    Some(Err(e)) => self.toast(Toast::error(person_text(&e))),
                }
            }
            Action::WriteByHand { doc_id, asks } => {
                let session = self.session.clone();
                let st = &mut self.ui.prepare.handwriting;
                st.write(ctx, &session, doc_id, asks);
            }
            Action::StopWriting => self.ui.prepare.handwriting.worker.stop(),
            Action::StopAgentWriting => {
                if let Some(agent) = &self.ui.prepare.handwriting.agent {
                    agent.stop();
                }
            }
            // Where the design does not show (Home, Jobs, the Journal) the key and a
            // late click change nothing: the person would not see it.
            Action::Undo(_) | Action::Redo(_) if !self.ui.workspace.shows_document() => {}
            // Undo with a bridge line in progress drops its last point
            // and undoes no command.
            Action::Undo(doc_id) if bridge_tool::undo_point(&mut self.ui.prepare, doc_id) => {}
            // An OK of Arrange once that waits is the last step: only that is
            // taken back.
            Action::Undo(doc_id) if self.ui.prepare.shape_preview.take_back(doc_id) => {}
            Action::Undo(doc_id) => {
                // An empty stack is no error (the shortcut is always there;
                // the macOS menu item dims).
                let nothing = {
                    let s = lock(&self.session);
                    s.doc_index(doc_id)
                        .is_ok_and(|i| !s.docs[i].undo.can_undo())
                };
                if nothing {
                    self.toast(Toast::info(NOTHING_TO_UNDO));
                } else {
                    self.execute("edit.undo", json!({ "doc_id": doc_id }));
                }
            }
            Action::Redo(doc_id) => {
                self.ui.prepare.shape_preview.take_back(doc_id);
                // Like Undo: an empty stack is a note, not an error.
                let nothing = {
                    let s = lock(&self.session);
                    s.doc_index(doc_id)
                        .is_ok_and(|i| !s.docs[i].undo.can_redo())
                };
                if nothing {
                    self.toast(Toast::info(NOTHING_TO_REDO));
                } else {
                    self.execute("edit.redo", json!({ "doc_id": doc_id }));
                }
            }
            Action::SetWorkspace(w) => self.ui.workspace = w,
            Action::ShowSimulation => self.show_simulation(),
            Action::EditPlotter(id) => self.show_preset(id),
            Action::ShowBlade { machine, tool } => self.show_blade(&machine, tool),
            Action::TestPatterns => {
                if let Some(doc_id) = self.new_project() {
                    self.run_on(doc_id, "tools.test_patterns", json!({}));
                }
            }
            Action::AddMachine { doc_id, preset_id } => self.add_machine(doc_id, &preset_id),
            Action::PickMachine {
                doc_id,
                machine,
                plotter_id,
            } => self.pick_machine(doc_id, machine, &plotter_id),
            Action::PickPreset {
                doc_id,
                machine,
                preset,
            } => {
                self.pick_preset_for(doc_id, &machine, &preset);
            }
            Action::TurnRoll(machine, from) => {
                self.turn_roll(&machine, from);
            }
            Action::Send { doc_id, plotter_id } => {
                // The first send that goes through folds the test cut card
                // of its material (in `sent`), never a failed one and never
                // a send to the simulator (a simulation is no test cut).
                self.send(ctx, doc_id, &plotter_id);
                self.fold_sent(ctx);
            }
            Action::SendSelected {
                doc_id,
                plotter_id,
                ids,
            } => {
                self.send_selected(ctx, doc_id, &plotter_id, &ids);
                self.fold_sent(ctx);
            }
            Action::SaveFile { doc_id, plotter_id } => {
                self.save_as_file(ctx, doc_id, plotter_id);
            }
            Action::PutOnCutList { doc_id, only } => {
                self.put_on_cut_list(doc_id, only);
                ctx.request_repaint();
            }
            Action::UseLastGood {
                job,
                doc_id,
                params,
            } => self.use_last_good(ctx, job, doc_id, params),
            Action::MakeAgain(entry) => {
                let after = recipes::PutBack::recipe(recipes::name(&entry));
                self.make_again(*entry, after);
            }
            Action::PutBack { doc_id } => {
                self.run_on(doc_id, "job.put_back", json!({}));
            }
            Action::CutTheTest { doc_id } => self.cut_the_test(doc_id),
            Action::CutTheLadder { doc_id, test } => {
                self.cut_the_ladder(doc_id, &test);
            }
            Action::TestInNewProject { doc_id, test } => {
                self.test_in_new_project(doc_id, &test);
            }
            Action::SendKey(doc_id) => self.send_key(ctx, doc_id),
            Action::AskOutcome(entry) => {
                let asked = {
                    let s = lock(&self.session);
                    let log = s.cut_log();
                    match log.get(&entry) {
                        Some(e) => outcome::RatingDialog::about(e, &s).ok_or_else(|| {
                            outcome::why_not_rated(e)
                                .unwrap_or(flatcraft_engine::cutlog::PEN_NOT_RATED)
                        }),
                        None => Err("That cut is no longer in the cut log."),
                    }
                };
                match asked {
                    Ok(d) => self.ui.outcome = Some(d),
                    Err(why) => self.toast(Toast::error(why.to_string())),
                }
            }
            Action::RecordOutcome {
                entry,
                blocks,
                ladders,
                note,
                new_blade,
                loaded,
            } => self.record_outcome(
                &entry,
                &blocks,
                &ladders,
                &note,
                new_blade,
                loaded.as_deref(),
            ),
            Action::CopyPath(path) => {
                let text = path.display().to_string();
                ctx.copy_text(text.clone());
                self.toast(Toast::info("Path copied").with_detail(text));
            }
            Action::CloseOthers(keep) => {
                let others: Vec<u64> = {
                    let s = lock(&self.session);
                    s.docs
                        .iter()
                        .map(|d| d.id())
                        .filter(|d| *d != keep)
                        .collect()
                };
                self.ui.close_queue = others;
                self.close_next_queued();
            }
            Action::Error(text) => self.toast(Toast::error(text)),
            Action::Notice(text) => self.toast(Toast::info(text)),
            Action::Info(text) => self.toast(Toast::info(text)),
            Action::Reveal(file) => {
                if let Err(e) = self.revealer.reveal(&file) {
                    self.toast(Toast::error(format!(
                        "Cannot open the folder of {}: {e}",
                        project_name(&file)
                    )));
                }
            }
            Action::OpenCapture => {
                let req = files::FileRequest {
                    title: "Open capture".into(),
                    filters: vec![files::filter("Capture fixture", &["jsonl"])],
                    ..Default::default()
                };
                if let Some(path) = self.files.pick_file(&req) {
                    match debug::read_capture(&path) {
                        Ok(c) => {
                            // Undo clear would close the new capture.
                            if matches!(self.ui.debug.undo, Some(debug::DebugUndo::Capture(_))) {
                                self.ui.debug.undo = None;
                            }
                            self.ui.debug.capture = Some(c);
                            self.ui.debug.tab = debug::DebugTab::Capture;
                            self.ui.debug.clear_selection();
                        }
                        Err(e) => self.toast(Toast::error(format!(
                            "Cannot read the capture {}: {e}",
                            display_name(&path)
                        ))),
                    }
                }
            }
            Action::ExportDebug(format) => self.export_debug(format),
            Action::SaveDebugReport {
                include_design,
                include_serials,
            } => self.save_debug_report(include_design, include_serials),
            Action::ShowSettings => self.ui.show_settings = true,
            Action::ManageMachines => self.show_machines(),
            Action::OpenMaterials { select } => self.show_materials(select),
            Action::KeepForPen { doc_id, step } => {
                let step = flatcraft_core::document::StepId(step);
                let kept = lock(&self.session).keep_for_pen(doc_id, step);
                if let Err(why) = kept {
                    self.toast(Toast::warning(why));
                }
            }
            Action::Blade { machine, answer } => self.answer_blade(&machine, answer),
            Action::ShowRecipes => self.open_recipes(),
            Action::SaveSetting {
                material,
                name,
                machine,
                blade,
                values,
                force_typed,
            } => {
                let from = flatcraft_engine::materials::SaveFrom::Job { force_typed };
                let blade = blade.as_deref();
                let r =
                    lock(&self.session).save_step_setting(&material, &machine, blade, values, from);
                match r {
                    Ok(_) => self.toast(Toast::info(materials_window::text::saved_setting(&name))),
                    Err(e) => self.toast(Toast::error(e)),
                }
            }
            Action::ShowWaiting => self.show_waiting(),
            Action::ToggleMachines => self.ui.prepare.panels.toggle(rails::SidePanel::Machines),
            Action::RememberEach(each) => {
                let result = lock(&self.session).update_prefs(|p| p.rotate_each = each);
                if let Err(e) = result {
                    self.toast(Toast::error(format!(
                        "Cannot store the Each object setting: {e}"
                    )));
                }
            }
            Action::RememberMaterialColours(on) => {
                let result = lock(&self.session).update_prefs(|p| p.show_material_colours = on);
                if let Err(e) = result {
                    self.toast(Toast::error(format!(
                        "Cannot store the Material colours setting: {e}"
                    )));
                }
            }
            Action::RememberSnap(s) => {
                let result = lock(&self.session).update_prefs(|p| {
                    p.snap.on = s.on;
                    p.snap.targets = s.targets;
                });
                if let Err(e) = result {
                    self.toast(Toast::error(format!(
                        "Cannot store the snapping choices: {e}"
                    )));
                }
            }
            Action::RememberPanels(users) => {
                let result = lock(&self.session).update_prefs(|p| rails::Panels::write(users, p));
                if let Err(e) = result {
                    self.toast(Toast::error(format!("Cannot store the panel choices: {e}")));
                }
            }
            Action::RememberSections(open) => {
                let result = lock(&self.session).update_prefs(|p| p.panel_sections.extend(open));
                if let Err(e) = result {
                    self.toast(Toast::error(format!(
                        "Cannot store which panel sections are open: {e}"
                    )));
                }
            }
            Action::HideTips(ids) => self.hide_tips(ids),
            Action::HideHint { doc_id, hint, note } => self.hide_hint(doc_id, hint, note),
            Action::ShowHiddenHints { doc_id } => self.show_hidden_hints(doc_id),
            Action::RememberCards(values) => {
                let result = lock(&self.session).update_prefs(|p| {
                    for (k, v) in values {
                        p.tool_cards.insert(k.clone(), v.to_string());
                    }
                });
                if let Err(e) = result {
                    self.toast(Toast::error(format!(
                        "Cannot store the tool card values: {e}"
                    )));
                }
            }
            Action::SetPin { id, pinned } => {
                let result = lock(&self.session).update_prefs(|p| {
                    p.ribbon_pins.retain(|x| x != id);
                    if pinned {
                        p.ribbon_pins.push(id.to_string());
                    }
                });
                if let Err(e) = result {
                    self.toast(Toast::error(format!("Cannot store the pins: {e}")));
                }
            }
            Action::Profiles(req) => profiles_window::apply(self, req),
            Action::ShowAbout => self.ui.about.open(&mut self.rng),
            Action::ShowShortcuts => {
                self.ui.settings.search.clear();
                self.ui.settings.page = settings_window::Page::Shortcuts;
                self.ui.show_settings = true;
            }
            Action::ShowHands => {
                self.ui.settings.search.clear();
                self.ui.settings.page = settings_window::Page::Handwriting;
                self.ui.show_settings = true;
            }
            Action::TroubleshootRated {
                entry,
                index,
                loaded,
            } => self.troubleshoot_rated(&entry, index, loaded.as_deref()),
            Action::Troubleshoot => {
                // It reads the document's job: from Home or Jobs it opens
                // in Prepare.
                if !self.ui.workspace.shows_document() {
                    self.ui.workspace = Workspace::Prepare;
                }
                self.ui.troubleshoot.open();
            }
            Action::PickHandwritingModel => settings_handwriting::pick(self, ctx),
            Action::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            // The jobs are stopping for a quit: it goes on by itself.
            Action::Quit if self.ui.quit_after_stop.is_some() => {}
            // A file is being written for a quit: the same.
            Action::Quit if self.file_save.quitting() => {}
            Action::Quit => {
                let dirty = self.dirty_docs();
                if !dirty.is_empty() {
                    self.ui.unsaved = Some(Unsaved::Quit {
                        asking: dirty[0],
                        answered: Vec::new(),
                    });
                } else if !self.docs_with_words(&[]).is_empty() {
                    self.ui.unsaved = Some(Unsaved::QuitWords {
                        answered: Vec::new(),
                    });
                } else if self.at_work().is_some() {
                    self.ui.unsaved = Some(Unsaved::Busy {
                        answered: Vec::new(),
                    });
                } else if self.unfinished_jobs() > 0 {
                    self.ask_about_jobs(Vec::new(), false);
                } else {
                    self.close_window(ctx);
                }
            }
            Action::Unsaved(asked, choice) => self.answer_unsaved(ctx, asked, choice),
            Action::Menu(cmd) => self.run_menu(ctx, cmd),
        }
    }

    /// Reuses the active document if it is pristine, else opens a new one,
    /// and goes to Layout. Returns the new project's document id, `None`
    /// when it failed (a toast says why).
    fn new_project(&mut self) -> Option<u64> {
        // Checked and acted on under one lock.
        let result = {
            let mut s = lock(&self.session);
            if s.may_be_replaced() {
                Ok(s.doc().id())
            } else {
                s.execute("document.new", json!({}), Origin::User)
                    .map(|_| s.doc().id())
            }
        };
        match result {
            Ok(id) => {
                self.ui.workspace = Workspace::Layout;
                Some(id)
            }
            Err(e) => {
                self.toast(Toast::error(person_text(&e)));
                None
            }
        }
    }

    /// Runs a card of Home's New row. Import asks for the file first, so
    /// a cancelled dialog leaves no empty project behind.
    fn start_with(&mut self, ctx: &egui::Context, start: home::Start) {
        match start {
            home::Start::Empty => {
                self.new_project();
            }
            home::Start::Open => self.apply_one(ctx, Action::OpenDialog),
            home::Start::Import => {
                let files = self.pick_imports();
                self.import_into(import_ask::Target::NewProject, files);
            }
            // No question first: the Quick check is the usual start, and
            // its panel fits it to any piece.
            home::Start::TestPatterns => self.apply_one(ctx, Action::TestPatterns),
        }
    }

    /// Closes the queued documents of "Close other tabs" without unsaved
    /// changes, and asks about the next one that has them.
    fn close_next_queued(&mut self) {
        while !self.ui.close_queue.is_empty() {
            let doc_id = self.ui.close_queue.remove(0);
            let dirty = {
                let s = lock(&self.session);
                match s.doc_index(doc_id) {
                    Ok(i) => s.docs[i].dirty,
                    // Closed meanwhile.
                    Err(_) => continue,
                }
            };
            if dirty || self.words_left(doc_id) > 0 {
                self.ui.unsaved = Some(self.close_question(doc_id));
                return;
            }
            self.close_document(doc_id, false);
        }
    }

    /// Closes a document because the person said so.
    fn close_document(&mut self, doc_id: u64, discard: bool) {
        let mut params = json!({ "doc_id": doc_id });
        if discard {
            params["discard_changes"] = json!(true);
        }
        if self.execute("document.close", params).is_some() {
            self.ui.prepare.handwriting.person_closed(doc_id);
        }
    }

    /// What to ask before this document closes: about its unsaved changes,
    /// else about the words that are not written.
    fn close_question(&self, doc_id: u64) -> Unsaved {
        if self.dirty_docs().contains(&doc_id) {
            Unsaved::Close(doc_id)
        } else {
            Unsaved::CloseWords(doc_id)
        }
    }

    /// How many handwritings of a document have words that are not written
    /// yet: no save keeps them.
    fn words_left(&self, doc_id: u64) -> usize {
        self.ui.prepare.handwriting.drafts.with_words(doc_id).len()
    }

    /// The open documents with such words, but the `answered` ones.
    fn docs_with_words(&self, answered: &[(u64, u64)]) -> Vec<u64> {
        let open: Vec<u64> = lock(&self.session).docs.iter().map(|d| d.id()).collect();
        let left = |doc: &u64| {
            self.words_left(*doc) > 0 && !answered.iter().any(|(answered, _)| answered == doc)
        };
        open.into_iter().filter(left).collect()
    }

    /// The question about such words in the documents `docs`.
    fn words_dialog(&self, docs: &[u64], quits: bool) -> dialog::Dialog {
        let written = &self.ui.prepare.handwriting.drafts;
        let of: Vec<(u64, handwriting::Of)> = (docs.iter())
            .flat_map(|doc| written.with_words(*doc).into_iter().map(|of| (*doc, of)))
            .collect();
        let words = match of.as_slice() {
            [(doc, handwriting::Of::Object(id))] => {
                let s = lock(&self.session);
                let doc = s.doc_index(*doc).ok().map(|i| &s.docs[i].document);
                let o = doc.and_then(|d| d.get(flatcraft_core::document::ObjectId(*id)));
                let name = o.map(|o| o.name.clone()).unwrap_or_default();
                format!("The new words of \"{name}\"")
            }
            [_] => "The words of the new handwriting".into(),
            all => format!("The new words of {} handwritings", all.len()),
        };
        let end = if quits {
            "FlatCraft quits"
        } else {
            "the project closes"
        };
        let title = match docs {
            [doc] => CLOSE_WORDS.replace("{name}", &self.doc_name(*doc)),
            _ => QUIT_WORDS.into(),
        };
        dialog::Dialog::new("unsaved", dialog::Kind::Warning, title)
            .about(docs.first().copied().unwrap_or_default())
            .body(format!(
                "{words} are not written yet. They are lost when {end}."
            ))
            .primary(CLOSE_ANYWAY)
            .primary_hint(CLOSE_ANYWAY_HINT)
            .cancel(KEEP_OPEN)
            .cancel_hint(KEEP_OPEN_WORDS_HINT)
            .safe_default()
    }

    /// Stable ids of the documents with unsaved changes.
    pub fn dirty_docs(&self) -> Vec<u64> {
        let s = lock(&self.session);
        s.docs.iter().filter(|d| d.dirty).map(|d| d.id()).collect()
    }

    /// Closes the window without asking again.
    fn close_window(&mut self, ctx: &egui::Context) {
        if self.file_save.writing() {
            self.ui.unsaved = None;
            self.hold_quit_for_file();
            return;
        }
        self.close_now(ctx);
    }

    /// [`Self::close_window`] without waiting for a file being written.
    fn close_now(&mut self, ctx: &egui::Context) {
        self.store_typed_name();
        self.store_typed_tool();
        self.ui.closing = true;
        self.ui.unsaved = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// Runs the answer of the unsaved-changes dialog to `asked`. An answer
    /// to a question that is no longer open does nothing.
    fn answer_unsaved(&mut self, ctx: &egui::Context, asked: Unsaved, choice: UnsavedChoice) {
        if self.ui.unsaved.as_ref() != Some(&asked) {
            return;
        }
        self.ui.unsaved = None;
        let closing = matches!(asked, Unsaved::Close(_) | Unsaved::CloseWords(_));
        match (asked, choice) {
            (_, UnsavedChoice::Cancel) => self.ui.close_queue.clear(),
            // Quitting loses the long work; jobs that are not finished are
            // asked about next.
            (Unsaved::Busy { answered }, _) => {
                if self.unfinished_jobs() > 0 {
                    self.ask_about_jobs(answered, true);
                } else {
                    self.close_window(ctx);
                }
            }
            (Unsaved::CloseWords(doc_id), _) => self.close_document(doc_id, false),
            (Unsaved::QuitWords { mut answered }, _) => {
                for doc in self.docs_with_words(&answered) {
                    if let Some(rev) = self.doc_revision(doc) {
                        answered.push((doc, rev));
                    }
                }
                self.ask_next_or_quit(ctx, answered);
            }
            // "Quit anyway": the jobs stop, then the window closes.
            (Unsaved::Jobs { .. }, _) => self.stop_jobs_and_quit(),
            (Unsaved::Close(doc_id), UnsavedChoice::Discard) => {
                self.close_document(doc_id, true);
            }
            (Unsaved::Close(doc_id), UnsavedChoice::Save) => {
                if self.save_for_close(doc_id) {
                    self.close_document(doc_id, false);
                } else {
                    // Not saved: "Close other tabs" stops here, as Quit does.
                    self.ui.close_queue.clear();
                }
            }
            (
                Unsaved::Quit {
                    asking,
                    mut answered,
                },
                choice,
            ) => {
                if choice == UnsavedChoice::Save && !self.save_for_close(asking) {
                    self.toast(Toast::warning(
                        "Not everything was saved, so FlatCraft stays open.",
                    ));
                    return;
                }
                // Changed while it was written (an agent): the file holds
                // the older state, so the question comes again.
                if choice == UnsavedChoice::Save && self.dirty_docs().contains(&asking) {
                    self.toast(Toast::warning(
                        "The document changed while it was saved, so FlatCraft asks again.",
                    ));
                    self.ui.unsaved = Some(Unsaved::Quit { asking, answered });
                    return;
                }
                // The revision after the answer (and after a save), so a
                // later change by an agent is asked about again.
                if let Some(rev) = self.doc_revision(asking) {
                    answered.retain(|(d, _)| *d != asking);
                    answered.push((asking, rev));
                }
                self.ask_next_or_quit(ctx, answered);
            }
        }
        // "Close other tabs" goes on with the next document, unless the
        // person cancelled (the queue is empty then).
        if closing && self.ui.unsaved.is_none() {
            self.close_next_queued();
        }
    }

    /// Quit goes on: the next document with unsaved changes that is not
    /// answered yet is asked about (also one an agent changed during the
    /// round). The window closes only when none is left.
    fn ask_next_or_quit(&mut self, ctx: &egui::Context, answered: Vec<(u64, u64)>) {
        let next = self
            .dirty_docs()
            .into_iter()
            .find(|d| !self.still_answered(&answered, *d));
        match next {
            Some(asking) => self.ui.unsaved = Some(Unsaved::Quit { asking, answered }),
            // The save question told about the words of the others.
            None if !self.docs_with_words(&answered).is_empty() => {
                self.ui.unsaved = Some(Unsaved::QuitWords { answered });
            }
            // Never quit straight away while a long command still runs:
            // ask first. A document it changes is asked about after it.
            None if self.at_work().is_some() => {
                self.ui.unsaved = Some(Unsaved::Busy { answered });
            }
            None if self.unfinished_jobs() > 0 => self.ask_about_jobs(answered, true),
            None => self.close_window(ctx),
        }
    }

    /// Asks "Quit FlatCraft?" about the jobs that are not finished now,
    /// remembering them (see [`UiState::quit_jobs`]). `by_itself`: it
    /// follows another answer, so it ignores clicks and keys for a moment
    /// (a second click meant for the dialog before), like the start check.
    fn ask_about_jobs(&mut self, answered: Vec<(u64, u64)>, by_itself: bool) {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        self.ui.quit_jobs = runner
            .jobs()
            .into_iter()
            .filter(|j| j.state.is_active())
            .map(|j| j.id)
            .collect();
        self.ui.jobs_question_since = by_itself.then(|| (self.clock)());
        self.ui.unsaved = Some(Unsaved::Jobs { answered });
    }

    /// Adds the jobs active now to the ones "Quit FlatCraft?" watches.
    fn note_quit_jobs(&mut self) {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        for j in runner.jobs() {
            if j.state.is_active() && !self.ui.quit_jobs.contains(&j.id) {
                self.ui.quit_jobs.push(j.id);
            }
        }
    }

    /// The jobs the quit question asked about have all ended: the quit
    /// goes on only when every one of them is done. One that failed or
    /// stopped closes the question instead, so the person sees what went
    /// wrong (its card, "How did it go?") and FlatCraft stays open.
    fn jobs_question_settled(&mut self, ctx: &egui::Context, answered: Vec<(u64, u64)>) {
        self.ui.unsaved = None;
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let all_done = self.ui.quit_jobs.iter().all(|id| {
            runner
                .get(*id)
                .is_none_or(|j| j.state == flatcraft_engine::jobs::JobState::Done)
        });
        self.ui.quit_jobs.clear();
        if all_done {
            self.ask_next_or_quit(ctx, answered);
        } else {
            self.toast(Toast::warning(QUIT_HELD_BACK));
        }
    }

    /// "Quit anyway" with jobs: every job stops at once (the queued ones
    /// are dropped, a running step stops at its next checkpoint, off the
    /// session lock), and the window closes once nothing runs any more
    /// ([`Self::quit_when_stopped`]). Nothing is sent after a stop.
    fn stop_jobs_and_quit(&mut self) {
        // Asked before the stop: a plotter that has its whole job cuts on,
        // and the notice must not say FlatCraft waits for it to stop.
        let watching = self.watching_a_plotter();
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        runner.stop_all();
        self.ui.quit_after_stop = Some(Instant::now() + QUIT_STOP_WAIT);
        if runner.busy() {
            self.toast(Toast::info(if watching {
                QUIT_STOPPING_WATCH
            } else {
                QUIT_STOPPING
            }));
        }
    }

    /// Closes the window once the jobs "Quit anyway" stopped have ended,
    /// or after [`QUIT_STOP_WAIT`] (a plotter that never answers must not
    /// keep the window open). Never waits in the frame.
    pub fn quit_when_stopped(&mut self, ctx: &egui::Context) {
        let Some(deadline) = self.ui.quit_after_stop else {
            return;
        };
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        if !runner.busy() || Instant::now() >= deadline {
            self.ui.quit_after_stop = None;
            self.close_window(ctx);
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }

    /// The document was answered in this Quit round and has not changed
    /// since.
    fn still_answered(&self, answered: &[(u64, u64)], doc: u64) -> bool {
        let rev = self.doc_revision(doc);
        answered.iter().any(|&(d, r)| d == doc && rev == Some(r))
    }

    /// The change counter of a document, `None` when it is gone.
    fn doc_revision(&self, doc: u64) -> Option<u64> {
        let s = lock(&self.session);
        s.doc_index(doc).ok().map(|i| s.docs[i].revision())
    }

    /// While Quit asks about a document that was saved or closed meanwhile
    /// (by an agent), it moves on to the next one, or quits.
    fn skip_settled_quit_question(&mut self, ctx: &egui::Context) {
        let answered = match &self.ui.unsaved {
            Some(Unsaved::Quit { asking, answered }) if !self.dirty_docs().contains(asking) => {
                answered
            }
            Some(Unsaved::QuitWords { answered }) if self.docs_with_words(answered).is_empty() => {
                answered
            }
            // Its project is gone, or the words are.
            Some(Unsaved::CloseWords(doc)) if self.words_left(*doc) == 0 => {
                // The click on Close still counts: it asks what holds now
                // (the writing may have ended meanwhile), or closes.
                let doc = *doc;
                self.ui.unsaved = None;
                self.ui.close_queue.insert(0, doc);
                self.close_next_queued();
                return;
            }
            _ => return,
        };
        let answered = answered.clone();
        self.ask_next_or_quit(ctx, answered);
    }

    /// Saves a document before it closes, asking for a path when it has
    /// none. False when the person cancelled the dialog or the save failed
    /// (a toast says why). A document that is gone counts as done.
    fn save_for_close(&mut self, doc_id: u64) -> bool {
        let has_path = {
            let s = lock(&self.session);
            match s.doc_index(doc_id) {
                Ok(i) => s.docs[i].path.is_some(),
                Err(_) => return true,
            }
        };
        let params = if has_path {
            json!({ "doc_id": doc_id })
        } else {
            // The dialog blocks without the lock.
            let (name, dir) = self.save_as_suggestion(doc_id);
            let req = files::FileRequest {
                title: format!("Save {}", self.doc_name(doc_id)),
                filters: vec![files::filter("FlatCraft project", &[PROJECT_EXTENSION])],
                file_name: Some(name),
                directory: dir,
            };
            match self.files.save_file(&req) {
                Some(path) => json!({ "doc_id": doc_id, "path": path }),
                None => return false,
            }
        };
        match self.save_project(params) {
            Some(v) => {
                self.saved(&v);
                true
            }
            None => false,
        }
    }

    /// Whether the document `doc_id` is no longer open.
    fn is_closed(&self, doc_id: u64) -> bool {
        lock(&self.session).doc_index(doc_id).is_err()
    }

    /// The name a tab shows for a document: its file name, or "Untitled N".
    pub fn doc_name(&self, doc_id: u64) -> String {
        let path = {
            let s = lock(&self.session);
            s.doc_index(doc_id)
                .ok()
                .and_then(|i| s.docs[i].path.clone())
        };
        path.as_deref()
            .map(project_name)
            .unwrap_or_else(|| self.ui.untitled_name(doc_id))
    }

    /// Asks for the files to import, in the order of their names: the
    /// platform dialogs do not agree on an order. Empty when cancelled.
    fn pick_imports(&mut self) -> Vec<PathBuf> {
        let mut files = self.files.pick_files(&import_dialog::import_request());
        import_dialog::sort_by_name(&mut files);
        files
    }

    /// Imports `files`, and asks first what has to be asked.
    fn import_into(&mut self, target: import_ask::Target, files: Vec<PathBuf>) {
        if !files.is_empty() {
            self.request_import(import_ask::Request {
                files,
                target,
                rest: Vec::new(),
                picks: Vec::new(),
            });
        }
    }

    /// Imports dropped, pasted or picked files whole as one command, into the
    /// document `doc_id`, or without it into the one active when the import
    /// begins: a project that opens before them (one long command at a
    /// time). `failed` were looked at and
    /// cannot be read: the notice names them too.
    fn import_files(
        &mut self,
        doc_id: Option<u64>,
        files: Vec<PathBuf>,
        failed: Vec<(PathBuf, String)>,
    ) {
        let params = match files.as_slice() {
            [one] if failed.is_empty() => json!({ "path": one }),
            _ => json!({ "paths": files }),
        };
        self.run_long(long::LongJob {
            work: long::Work::Command {
                doc_id,
                command: "object.import",
                params,
            },
            then: long::Then::ImportToPrepare {
                failed,
                from: self.ui.workspace,
                again: None,
            },
        });
    }

    /// Copies what the Trace dialog needs under one lock and opens it.
    fn open_trace(&mut self, ctx: &egui::Context, doc_id: u64, id: u64) {
        let src = {
            let s = lock(&self.session);
            if s.doc().id() != doc_id {
                None
            } else {
                s.doc()
                    .document
                    .get(flatcraft_core::document::ObjectId(id))
                    .and_then(|o| match &o.source {
                        flatcraft_core::document::Source::Raster { bytes, trace, .. } => {
                            Some(import_dialog::TraceSource {
                                doc_id,
                                id,
                                name: o.name.clone(),
                                bytes: bytes.clone(),
                                settings: trace.clone(),
                                rev: import_dialog::SourceRev::of(bytes, trace, &o.geometry),
                                shapes: o.shapes.clone(),
                                limit_offset_mm:
                                    flatcraft_engine::commands::object::limit_offset_mm(&s),
                            })
                        }
                        _ => None,
                    })
            }
        };
        match src {
            Some(src) => {
                self.ui.trace = Some(import_dialog::TraceDialog::open(
                    ctx,
                    src,
                    self.tracer.clone(),
                ));
            }
            None => self.toast(Toast::warning(
                "That image is gone, so there is nothing to trace.",
            )),
        }
    }

    /// The file name and folder the Save As dialog suggests: the
    /// document's own file if it has one, else "Untitled N.flatcraft".
    pub fn save_as_suggestion(&self, doc_id: u64) -> (String, Option<PathBuf>) {
        let current = {
            let s = lock(&self.session);
            s.doc_index(doc_id)
                .ok()
                .and_then(|i| s.docs[i].path.clone())
        };
        if current.is_none() && self.ui.recovered_names.contains_key(&doc_id) {
            let name = self.ui.untitled_name(doc_id);
            return (format!("{name}.{PROJECT_EXTENSION}"), None);
        }
        match (current, self.ui.untitled.get(&doc_id)) {
            (Some(path), _) => (display_name(&path), path.parent().map(Path::to_path_buf)),
            (None, Some(n)) => (format!("Untitled {n}.{PROJECT_EXTENSION}"), None),
            (None, None) => (format!("Untitled.{PROJECT_EXTENSION}"), None),
        }
    }

    /// Asks where to save the export of `d` (the document's name with the
    /// format's extension, next to the project file), then runs
    /// `document.export` as the person. A failed write is an error toast
    /// with the reason.
    fn export(&mut self, d: export_dialog::ExportDialog) {
        let ext = d.format.extension();
        let (name, dir) = self.save_as_suggestion(d.doc_id);
        let name = Path::new(&name)
            .with_extension(ext)
            .to_string_lossy()
            .into_owned();
        let req = files::FileRequest {
            title: "Export".into(),
            filters: vec![files::filter(d.format.label(), &[ext])],
            file_name: Some(name),
            directory: dir,
        };
        // Before the save dialog: the selection can change while it is open.
        let selected: Vec<u64> = {
            let s = lock(&self.session);
            let doc = s.doc_index(d.doc_id).ok().map(|i| &s.docs[i]);
            let ids = doc.into_iter().flat_map(|d| d.selection.iter());
            ids.map(|id| id.0).collect()
        };
        let Some(path) = self.files.save_file(&req) else {
            return;
        };
        let scope = match d.scope {
            flatcraft_engine::export::ExportScope::Selected => "selected",
            flatcraft_engine::export::ExportScope::All => "all",
        };
        let params = json!({
            "path": path,
            "format": ext,
            "scope": scope,
            "selected": selected,
            "include_skipped": d.include_skipped,
            // Always what the window showed: the command counts the steps by
            // the lines it writes, which the window does not know.
            "layers": d.layers.id(),
        });
        self.run_long(long::LongJob {
            work: long::Work::Command {
                doc_id: Some(d.doc_id),
                command: "document.export",
                params,
            },
            then: long::Then::Export(path),
        });
    }

    /// Saves the rows the shown Debug tab shows in `format`, to a file
    /// the person picks. No serial goes in.
    fn export_debug(&mut self, format: flatcraft_engine::debug_export::ExportFormat) {
        let tab = self.ui.debug.tab;
        let stamp = jiff::ZonedDateTime::now().strftime("%Y%m%d-%H%M%S");
        let req = files::FileRequest {
            title: tab.export_title().into(),
            filters: vec![files::filter(format.label(), &[format.filter_ext()])],
            file_name: Some(format!(
                "flatcraft-{}-{stamp}.{}",
                tab.file_word(),
                format.file_suffix()
            )),
            ..Default::default()
        };
        let Some(path) = self.files.save_file(&req) else {
            return;
        };
        let (text, n) = match debug::tab_text(self, format, false) {
            Some(Ok(done)) => done,
            Some(Err(why)) => return self.toast(Toast::error(why)),
            None => return self.toast(Toast::error(debug::NOTHING_YET)),
        };
        match std::fs::write(&path, text) {
            Ok(()) => self.toast(
                Toast::success("Exported. The bytes are out of the lab and on the record!")
                    .with_detail(format!(
                        "Wrote {} to {}",
                        debug::rows_word(n),
                        display_name(&path)
                    ))
                    .with_reveal(path),
            ),
            Err(e) => self.toast(Toast::error(format!(
                "Cannot write {}: {e}",
                display_name(&path)
            ))),
        }
    }

    /// Asks where to save a debug report, then runs `debug.report` as the
    /// person on the long worker: the zip is packed off the session lock
    /// and off the window's thread. The report is about the machine a send
    /// goes to now. A failed write is an error toast with the reason.
    fn save_debug_report(&mut self, include_design: bool, include_serials: bool) {
        let date = jiff::ZonedDateTime::now().strftime("%Y-%m-%d").to_string();
        let req = files::FileRequest {
            title: "Save debug report".into(),
            filters: vec![files::filter("Zip archive", &["zip"])],
            file_name: Some(flatcraft_engine::debug_report::file_name(&date)),
            directory: None,
        };
        let Some(path) = self.files.save_file(&req) else {
            return;
        };
        let machine_id = self
            .ui
            .cut
            .machine_cache
            .as_ref()
            .and_then(|(_, c)| c.machine.as_ref())
            .map(|m| m.id.0.clone());
        self.run_long(long::LongJob {
            work: long::Work::Command {
                doc_id: None,
                command: "debug.report",
                params: json!({
                    "path": path,
                    "include_design": include_design,
                    "include_serials": include_serials,
                    "machine_id": machine_id,
                }),
            },
            then: long::Then::DebugReport(path),
        });
    }

    /// The toast of a debug report saved to `path`.
    fn debug_report_saved(&mut self, path: &Path, _: &Value) {
        let path = path.to_path_buf();
        self.toast(
            Toast::success("Debug report saved. Time to hunt some bugs!")
                .with_detail(format!(
                    "Wrote {}. Attach it to your bug report.",
                    display_name(&path)
                ))
                .with_reveal(path),
        );
    }

    /// The toast of a finished export to `path`.
    fn exported(&mut self, path: &Path, v: &Value) {
        let path = path.to_path_buf();
        let shapes = v["shapes"].as_u64().unwrap_or(0);
        let what = if shapes == 1 {
            "1 shape".to_string()
        } else {
            format!("{shapes} shapes")
        };
        self.toast(
            Toast::success("Exported. Your shapes are ready for the next adventure!")
                .with_detail(format!("Wrote {what} to {}", display_name(&path)))
                .with_reveal(path),
        );
        for w in v["warnings"].as_array().into_iter().flatten() {
            if let Some(w) = w.as_str() {
                self.toast(Toast::warning(w.to_string()));
            }
        }
    }

    /// Shows the simulation view of the Prepare workspace.
    fn show_simulation(&mut self) {
        self.ui.workspace = Workspace::Prepare;
        self.ui.cut.sim_view = true;
    }

    /// True when the queued job of the send reply `result` has an
    /// unfinished job ahead of it on its machine. Never call it while
    /// holding the session lock.
    fn waits_its_turn(&self, result: &Value) -> bool {
        let Some(id) = result["job_id"].as_u64() else {
            return true;
        };
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let jobs = runner.jobs();
        let Some(me) = jobs.iter().find(|j| j.id.0 == id) else {
            return true;
        };
        jobs.iter()
            .any(|j| j.machine == me.machine && j.id < me.id && j.state.is_active())
    }

    /// The job of the send reply `result` and its machine's name, when
    /// the job goes to a plotter (USB or the test machine), not to a file.
    /// Never call it while holding the session lock.
    fn plotter_job(&self, result: &Value) -> Option<(flatcraft_engine::jobs::JobId, String)> {
        let id = flatcraft_engine::jobs::JobId(result["job_id"].as_u64()?);
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let frozen = runner.frozen(id)?;
        if !flatcraft_engine::machines::kind(&frozen.profile).moves_a_knife() {
            return None;
        }
        Some((id, runner.get(id)?.machine_name))
    }

    /// The toast of a finished send: the written files and a link that
    /// shows them in the file manager.
    /// `material` is the material of the send: its test cut card folds.
    fn sent(&mut self, result: &Value, material: Option<String>) {
        // A project of several steps sent to the simulator shows in Jobs,
        // also while it waits its turn: the preview plays each step once
        // it ran (`pump_sim_jobs`).
        let sim_job = result["job_id"]
            .as_u64()
            .filter(|_| result["simulated"].is_null())
            .map(flatcraft_engine::jobs::JobId)
            .filter(|id| {
                let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
                runner.frozen(*id).is_some_and(|f| {
                    f.steps.iter().any(|st| {
                        matches!(st.payload, flatcraft_engine::jobs::Payload::Simulate(_))
                    })
                })
            });
        if let Some(id) = sim_job {
            self.show_job(id);
        }
        // Behind another job of its machine: nothing went out yet. A job
        // with nothing ahead of it waits for the person at its start
        // check, not for its turn: the check says so.
        if result["state"].as_str() == Some("queued") {
            if self.waits_its_turn(result) {
                match self.plotter_job(result) {
                    // A plotter's job: where it is next, and the way there.
                    Some((job, machine)) => {
                        let toast = Toast::info(toasts::up_next_notice(&machine))
                            .with_action(toasts::ToastAction::ShowJob(job));
                        self.notices.up_next(toast.id, job);
                        self.toast(toast);
                    }
                    None => self.toast(Toast::info(QUEUED)),
                }
            }
            return;
        }
        if let Some(m) = material {
            self.ui.sent_materials.push(m);
        }
        if sim_job.is_some() {
            return;
        }
        // A send to the simulator writes and cuts nothing: Jobs shows its
        // job and plays the run the send stored, from 0 at the plotter's
        // speed. The toast comes when it reaches the end.
        if result["simulated"].as_bool() == Some(true) {
            let run = lock(&self.session).last_sim().cloned();
            if let Some(id) = result["job_id"].as_u64() {
                let id = flatcraft_engine::jobs::JobId(id);
                let run = self.keep_sent_run(id, run);
                self.show_job(id);
                if let Some(run) = run {
                    self.ui.jobs.sim.play_step(id, 0, run);
                }
            }
            return;
        }
        if let Some(e) = result["cut_log_error"].as_str() {
            self.toast(Toast::error(e.to_string()));
        }
        let blade_line = result["job_id"]
            .as_u64()
            .and_then(|id| self.file_passed_by(flatcraft_engine::jobs::JobId(id)));
        let wrote = |note: Toast, wrote: String| match blade_line {
            Some((line, set)) => note
                .with_detail(format!("{wrote}\n{line}"))
                .with_action(set),
            None => note.with_detail(wrote),
        };
        // The one-tap rating on the end note of a cut on a plotter, never
        // after File Output. "How did it go?" no longer opens by itself.
        let rating = result["cut_log_entry"].as_str().and_then(|id| {
            let s = lock(&self.session);
            let log = s.cut_log();
            log.get(id).and_then(|e| outcome::toast_rating(e, &s))
        });
        let files: Vec<PathBuf> = result["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(PathBuf::from))
            .collect();
        // About one send in five, the toast quotes Star Wars instead;
        // otherwise a maker says it (one of the About dialog's quotes).
        let punch = self.rng.one_in(PUNCH_IT_ODDS);
        let quote = if punch {
            String::new()
        } else {
            let quotes: Vec<_> = about::send_quotes().collect();
            match quotes.len() {
                0 => "Ship it!".to_string(),
                n => about::credited(quotes[self.rng.below(n)]),
            }
        };
        let Some(first) = files.first().cloned() else {
            let note = Toast::success(if punch {
                PUNCH_IT.to_string()
            } else {
                format!("Sent. {quote}")
            });
            match rating {
                Some(rate) => self.rating_note(note.with_action(rate)),
                None => self.toast(note),
            }
            return;
        };
        if punch {
            let note = wrote(Toast::success(PUNCH_IT), first.display().to_string());
            self.toast(note.with_reveal(first));
            return;
        }
        let names: Vec<String> = files.iter().map(|f| display_name(f)).collect();
        let dir = first
            .parent()
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        let note = Toast::success(format!("Sent! {quote}"));
        let note = wrote(note, format!("Wrote {} to {dir}", names.join(", ")));
        self.toast(note.with_reveal(first));
    }

    /// Shows the end note `note` with its one-tap rating. One rating note
    /// has buttons at a time: an older one loses them and fades from now.
    fn rating_note(&mut self, note: Toast) {
        let now = (self.clock)();
        for t in &mut self.ui.toasts {
            if matches!(t.action, Some(toasts::ToastAction::Rate { .. })) {
                t.action = None;
                t.restart(now);
            }
        }
        self.toast(note);
    }

    /// A one-tap rating on the end note `toast`: step `step` of the cut
    /// `entry` came out `result`. Kept as "How did it go?" keeps it (an
    /// own record of origin Send); the same note then says thanks, with
    /// Change..., and fades like a success note. A failure is an error
    /// note with the reason, and the buttons stay.
    fn rate_in_toast(
        &mut self,
        toast: u64,
        entry: &str,
        step: u32,
        result: flatcraft_materials::record::CutResult,
    ) {
        use flatcraft_materials::record::CutResult;
        let answer = outcome::one_tap_answer(step, result);
        let rated = lock(&self.session).record_rating(entry, &[answer], "", false);
        match rated {
            Ok(r) => {
                let now = (self.clock)();
                if let Some(t) = self.ui.toasts.iter_mut().find(|t| t.id == toast) {
                    t.text = if result == CutResult::Worked && r.worked {
                        outcome::THANKS_SETTING
                    } else {
                        outcome::THANKS
                    }
                    .to_string();
                    t.action = Some(toasts::ToastAction::ChangeRating {
                        entry: entry.to_string(),
                    });
                    t.restart(now);
                }
                if let Some(w) = r.warning {
                    self.toast(Toast::warning(w));
                }
            }
            // As the question says it; the buttons stay for another try.
            Err(e) => self.toast(Toast::error(format!("{}{e}", outcome::NOT_SAVED))),
        }
    }

    /// A rating note whose cut was rated another way ("Rate this cut",
    /// Jobs, the Journal) or left the journal asks no more: it loses its
    /// buttons and fades from `now` like a plain note.
    fn drop_stale_ratings(&mut self, now: std::time::Instant) {
        if !self
            .ui
            .toasts
            .iter()
            .any(|t| matches!(t.action, Some(toasts::ToastAction::Rate { .. })))
        {
            return;
        }
        let log = lock(&self.session).cut_log();
        for t in &mut self.ui.toasts {
            let Some(toasts::ToastAction::Rate { entry, .. }) = &t.action else {
                continue;
            };
            let open =
                !log.removed.contains(entry) && log.get(entry).is_some_and(|e| e.rating.is_none());
            if !open {
                t.action = None;
                t.restart(now);
            }
        }
    }

    /// More..., Rate... and Change... of a rating note: "How did it go?"
    /// about `entry` (with its answers so far) opens once no other dialog
    /// is open, and the note loses its button and fades from now.
    fn rate_in_dialog(&mut self, toast: u64, entry: &str) {
        let now = (self.clock)();
        if let Some(t) = self.ui.toasts.iter_mut().find(|t| t.id == toast) {
            t.action = None;
            t.restart(now);
        }
        let asked = {
            let s = lock(&self.session);
            let log = s.cut_log();
            match log.get(entry) {
                Some(e) => outcome::RatingDialog::about(e, &s)
                    .ok_or(outcome::why_not_rated(e).unwrap_or(outcome::NOTHING_TO_RATE)),
                None => Err(outcome::NOT_IN_JOURNAL),
            }
        };
        match asked {
            // It opens in the next frame; behind a dialog it waits its
            // turn.
            Ok(d) => self.ui.outcome_next.push_back(d),
            Err(why) => self.toast(Toast::error(why)),
        }
    }

    /// Opens a project file off the session lock (see [`long`]); then
    /// [`Self::opened`] puts it first in the recent list and goes to
    /// Layout. A failure is a toast that says why. `replaces` is a
    /// recent entry the file was located for: it leaves the list when the
    /// file opened from another place.
    fn open_project(&mut self, path: &Path, replaces: Option<PathBuf>) {
        self.run_long(long::LongJob {
            work: long::Work::Open(path.to_path_buf()),
            then: long::Then::Open {
                path: path.to_path_buf(),
                replaces,
            },
        });
    }

    /// What follows an open project: the recent list, its picture, the
    /// warnings and Layout.
    fn opened(&mut self, path: &Path, v: &Value) {
        self.remember_recent(path, false);
        self.refresh_thumbnail(path);
        for w in v["warnings"].as_array().into_iter().flatten() {
            if let Some(w) = w.as_str() {
                self.toast(Toast::warning(w.to_string()));
            }
        }
        self.ui.workspace = Workspace::Layout;
        self.ui.prepare.sources.check_pending = true;
    }

    /// A recovered copy opened (`v`, the reply of `project.open`): its
    /// tab keeps the copy's name when it has no path, its copy in this
    /// window's folder is autosave's from now on, the toast says to save
    /// it, and Home's list is read again.
    fn recovered(&mut self, work: &long::Work, v: &Value) {
        let long::Work::Recover { recovered, .. } = work else {
            return;
        };
        let name = recovered.entry.name.clone();
        for w in v["warnings"].as_array().into_iter().flatten() {
            if let Some(w) = w.as_str() {
                self.toast(Toast::warning(w.to_string()));
            }
        }
        let doc = {
            let s = lock(&self.session);
            v["index"]
                .as_u64()
                .and_then(|i| s.docs.get(usize::try_from(i).ok()?))
                .map(|d| d.id())
        };
        if let Some(doc) = doc {
            if v["path"].is_null() {
                self.ui.recovered_names.insert(doc, name.clone());
            }
            self.autosave.adopted(doc);
        }
        self.toast(Toast::info(home::recovered_toast(&name)));
        home::refresh_recovered(self);
        self.ui.workspace = Workspace::Layout;
        self.ui.prepare.sources.check_pending = true;
    }

    /// Makes Home read the picture of `path` again: a save wrote a new
    /// one into the project file (`thumbnail.png`), and an open may show a
    /// file that changed elsewhere.
    fn refresh_thumbnail(&mut self, path: &Path) {
        let id = flatcraft_engine::thumbnails::project_id(path);
        self.ui.home.forget_texture(&id);
    }

    /// Takes a project off the recent list, with its details and picture.
    fn remove_recent(&mut self, path: &Path) {
        let path = path.to_path_buf();
        let result = lock(&self.session).update_prefs(|p| {
            p.recent_projects.retain(|x| x != &path);
            p.prune_recent_details();
        });
        if let Err(e) = result {
            self.toast(Toast::error(format!(
                "Cannot store the recent projects: {e}"
            )));
        }
        let id = flatcraft_engine::thumbnails::project_id(&path);
        self.ui.home.forget_texture(&id);
    }

    /// Notes the workspace the active project is in, for Home's recent
    /// list. The preferences are written only when it changed.
    fn note_workspace(&mut self) {
        let workspace = self.ui.workspace;
        // Home and Jobs do not show the document: they are never stored.
        if !workspace.shows_document() {
            return;
        }
        let path = lock(&self.session).doc().path.clone();
        let Some(path) = path else {
            return;
        };
        let path = std::path::absolute(&path).unwrap_or(path);
        let seen = Some((path.clone(), workspace));
        if self.ui.home.last_seen == seen {
            return;
        }
        self.ui.home.last_seen = seen;
        let Some(name) = workspace.saved_key() else {
            return;
        };
        let stale = {
            let s = lock(&self.session);
            s.prefs.recent_projects.contains(&path)
                && s.prefs.recent_detail(&path).map(|d| d.workspace.as_str()) != Some(name)
        };
        if stale {
            let result = lock(&self.session).update_prefs(|p| {
                if !p.recent_projects.contains(&path) {
                    return;
                }
                match p.recent_details.iter_mut().find(|d| d.path == path) {
                    Some(d) => d.workspace = name.to_string(),
                    None => p
                        .recent_details
                        .push(flatcraft_engine::prefs::RecentDetail {
                            path: path.clone(),
                            opened_unix_s: 0,
                            workspace: name.to_string(),
                        }),
                }
            });
            if let Err(e) = result {
                self.toast(Toast::error(format!(
                    "Cannot store the recent projects: {e}"
                )));
            }
        }
    }

    fn saved(&mut self, result: &Value) {
        if let Some(path) = result["path"].as_str() {
            let path = PathBuf::from(path);
            self.remember_recent(&path, true);
            self.refresh_thumbnail(&path);
            let full = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
            self.toast(
                Toast::success("Saved")
                    .with_detail(full.display().to_string())
                    .with_reveal(full),
            );
        }
    }

    /// Puts the project first in the recent list and stores it. Only the
    /// recent list (and, with `saved`, the last save folder) changes: the
    /// file is read again first, so a preference another FlatCraft process
    /// stored meanwhile is kept.
    fn remember_recent(&mut self, path: &Path, saved: bool) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let now = (self.wall_clock)()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let workspace = match self.ui.workspace {
            Workspace::Prepare => Workspace::Prepare,
            _ => Workspace::Layout,
        }
        .saved_key()
        .expect("Layout and Prepare have a key");
        // A workspace that does not show the document (Home, Jobs, the Journal) keeps
        // the one stored; a new entry starts in Layout.
        let keep = !self.ui.workspace.shows_document();
        let result = lock(&self.session).update_prefs(|p| {
            let recent = &mut p.recent_projects;
            recent.retain(|p| p != &path);
            recent.insert(0, path.clone());
            recent.truncate(MAX_RECENT);
            let detail = match p.recent_details.iter_mut().find(|d| d.path == path) {
                Some(d) => d,
                None => {
                    p.recent_details
                        .push(flatcraft_engine::prefs::RecentDetail {
                            path: path.clone(),
                            ..Default::default()
                        });
                    p.recent_details.last_mut().expect("just pushed")
                }
            };
            detail.opened_unix_s = now;
            if !keep || detail.workspace.is_empty() {
                detail.workspace = workspace.to_string();
            }
            p.prune_recent_details();
            if saved {
                p.last_save_folder = path.parent().map(Path::to_path_buf);
            }
        });
        if let Err(e) = result {
            self.toast(Toast::error(format!(
                "Cannot store the recent projects: {e}"
            )));
        }
    }

    /// The label of the agent pill, or `None` in a normal window.
    pub fn agent_status(&self, now: Instant) -> Option<&'static str> {
        if !self.agent {
            return None;
        }
        let s = lock(&self.session);
        if s.agent_disconnected {
            return Some(AGENT_DISCONNECTED);
        }
        Some(match s.last_agent_activity {
            Some(t) if now.saturating_duration_since(t) < AGENT_ACTIVE => AGENT_CONNECTED,
            _ => AGENT_IDLE,
        })
    }

    /// Tells the person once that the agent's connection closed: the
    /// window stays open, with everything in it.
    fn tell_agent_gone(&mut self) {
        if !self.agent || self.agent_gone_told {
            return;
        }
        if lock(&self.session).agent_disconnected {
            self.agent_gone_told = true;
            self.toast(Toast::info(AGENT_GONE));
        }
    }
}

/// Why the write of `path` failed, in plain words, when `e` is the
/// engine's "cannot write <path>: ..." failure; `None` for any other error.
/// The reason is read from the file system and the OS error code, never
/// from the OS's own words.
pub fn write_failed(path: &Path, e: &CommandError) -> Option<&'static str> {
    let CommandError::Failed(m) = e else {
        return None;
    };
    if !m.starts_with(&format!("cannot write {}", path.display())) {
        return None;
    }
    if path.parent().is_some_and(|p| !p.is_dir()) {
        return Some("the folder is not there");
    }
    let code = m
        .rsplit_once("(os error ")
        .and_then(|(_, c)| c.trim_end_matches(')').parse::<i32>().ok());
    use std::io::ErrorKind;
    Some(
        match code.map(|c| std::io::Error::from_raw_os_error(c).kind()) {
            Some(ErrorKind::NotFound) => "the folder is not there",
            Some(ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem) => {
                "FlatCraft may not write there"
            }
            Some(ErrorKind::StorageFull) => "the disk is full",
            _ => "the file could not be written there",
        },
    )
}

/// The notice for a file FlatCraft cannot import: its name, and why as the
/// line under it, without the path the engine puts before it.
fn unreadable(path: &Path, why: &str) -> Toast {
    let (shown, name) = (path.display().to_string(), display_name(path));
    // "Failed: <path>: <why>", "Not found: file <path>".
    let why = match why.split_once(&shown) {
        Some((_, "")) => "The file was not found",
        Some((_, rest)) => rest.trim_start_matches(": "),
        None => why.split_once(": ").map_or(why, |(_, rest)| rest),
    };
    let mut why = why.replace(&shown, &name);
    if let Some(first) = why.get(..1) {
        why.replace_range(..1, &first.to_uppercase());
    }
    if !why.ends_with('.') {
        why.push('.');
    }
    Toast::error(format!("FlatCraft cannot read {name}.")).with_detail(why)
}

/// What moves the imported objects of the reply `v` back to where their files
/// have them; empty when their arranging is an undo step of its own.
fn own_places(v: &Value) -> Vec<(u64, f64, f64)> {
    serde_json::from_value(v["own_places"].clone()).unwrap_or_default()
}

/// The notice of the imported files or pages of the reply `v` that were put
/// next to each other in document `doc_id` at `revision`, with the way back
/// to the places the files gave. `failure` is the notice of what did not
/// come in; both are one.
fn arranged_notice(doc_id: u64, revision: u64, v: &Value, failure: Option<Toast>) -> Toast {
    let mut title = format!("{} imported side by side", import_ask::said::came(v));
    let mut detail = import_ask::said::kinds(v).ask().to_string();
    let (mut after, mut toast) = (None, Toast::info(""));
    if let Some(f) = failure {
        title = format!("{title}. {}", f.text);
        after = f.detail;
        if let Some(why) = &after {
            detail = format!("{why}\n\n{detail}");
        }
        toast = Toast::error("");
    }
    toast.text = title;
    toast.detail = Some(detail);
    toast.sticky().with_action(toasts::ToastAction::OwnPlaces {
        doc_id,
        revision,
        after,
        asked: None,
        split: None,
        back: own_places(v),
        came: import_ask::said::kinds(v),
    })
}

/// The text of a command error for a person. Missing things and refusals
/// read without their "Not found: " or "Refused: " prefix, so a refusal
/// shows as "The plotter is not connected. ..."
pub fn person_text(e: &CommandError) -> String {
    match e {
        CommandError::NotFound(m)
        | CommandError::Refused(m)
        | CommandError::UnitMissing { text: m, .. } => m.clone(),
        other => other.to_string(),
    }
}

/// A new window's clipboard token: 16 random bytes in hex. Never the
/// seeded `rng`: every test window would share it.
fn clip_token() -> Vec<u8> {
    let mut r = rng::XorShift::new(rng::XorShift::clock_seed());
    format!("{:016x}{:016x}", r.next_u64(), r.next_u64()).into_bytes()
}

/// Locks the session. A panic in another holder does not take the window down.
pub fn lock(session: &SharedSession) -> MutexGuard<'_, Session> {
    session.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The name of a project for tabs, dialogs and Home's recent list: its
/// file name without a trailing ".flatcraft" (any case), so
/// "my.design.flatcraft" is "my.design". A name that is only the
/// extension stays as it is.
pub fn project_name(path: &Path) -> String {
    let name = display_name(path);
    let ext = format!(".{PROJECT_EXTENSION}");
    let cut = name.len().saturating_sub(ext.len());
    match name.get(cut..) {
        Some(tail) if cut > 0 && tail.eq_ignore_ascii_case(&ext) => name[..cut].to_string(),
        _ => name,
    }
}

/// The file name of a path, for messages and file dialogs.
pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Size of icons in buttons, in points.
pub const ICON_SIZE: f32 = metrics::ICON_BAR;

/// The smallest window (logical points). The ribbon, the app bar and the
/// Prepare bar are tested at this width: nothing is cut off or out of reach.
pub const MIN_WINDOW: [f32; 2] = [900.0, 600.0];

/// The two looks of an icon-only button (docs/design/ui-rules.md, Icon
/// buttons).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconLook {
    /// A framed button: the actions in panels, cards and the timeline.
    Boxed,
    /// No frame until the pointer is on it: the app bar, in the style of
    /// a title bar.
    Flat,
}

/// An icon-only button in `look`, with an [`ICON_SIZE`] icon. `name` is
/// its accessible name and the title of its hover card, `card` says what
/// it does, and `why` dims it and says why. Every icon button with a bar
/// icon is built here (or in [`icon_toggle`]).
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    look: IconLook,
    name: &str,
    card: &str,
    why: Option<&str>,
) -> egui::Response {
    icon_button_sized(ui, icon, false, look, name, card, why, None)
}

/// [`icon_button`] for an icon that opens a panel: it looks pressed
/// while the panel is `on`, and says so to a screen reader. `why` dims it.
pub fn icon_toggle(
    ui: &mut egui::Ui,
    icon: Icon,
    look: IconLook,
    name: &str,
    card: &str,
    on: bool,
    why: Option<&str>,
) -> egui::Response {
    icon_button_sized(ui, icon, false, look, name, card, why, Some(on))
}

/// [`icon_button`] with a [`metrics::ICON_SMALL`] icon in a square of
/// [`metrics::ICON_BUTTON`], for an action that sits beside a line of
/// text (a note's trash button).
pub fn small_icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    look: IconLook,
    name: &str,
    card: &str,
    why: Option<&str>,
) -> egui::Response {
    icon_button_sized(ui, icon, true, look, name, card, why, None)
}

/// The one builder of [`icon_button`], [`icon_toggle`] and
/// [`small_icon_button`]: an [`ICON_SIZE`] icon, or a `small`
/// [`metrics::ICON_SMALL`] one in an [`metrics::ICON_BUTTON`] square; `on`
/// is the pressed state of a toggle, `None` for a plain button. A dimmed one
/// keeps the click from what lies under it.
#[allow(clippy::too_many_arguments)]
fn icon_button_sized(
    ui: &mut egui::Ui,
    icon: Icon,
    small: bool,
    look: IconLook,
    name: &str,
    card: &str,
    why: Option<&str>,
    on: Option<bool>,
) -> egui::Response {
    let size = if small {
        metrics::ICON_SMALL
    } else {
        ICON_SIZE
    };
    let tex = icons::texture(ui.ctx(), icon, size);
    let image = egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(size),
    ))
    .alt_text(name);
    // A flat toggle shows its pressed frame while it is on.
    let framed = look == IconLook::Boxed || on == Some(true);
    let mut button = egui::Button::image(image).frame_when_inactive(framed);
    if let Some(on) = on {
        button = button.selected(on);
    }
    let r = if !small {
        ui.add_enabled(why.is_none(), button)
    } else {
        // A small icon in a square of the compact icon button.
        ui.scope(|ui| {
            ui.spacing_mut().button_padding =
                egui::Vec2::splat((metrics::ICON_BUTTON - size) / 2.0);
            ui.add_enabled(why.is_none(), button)
        })
        .inner
    };
    if why.is_some() {
        groups::keep_clicks(ui, r.rect, r.id);
    }
    if let Some(on) = on {
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::accesskit::Role::Button, why.is_none(), on, name)
        });
    }
    groups::card(&r, name, card, why, false);
    // Remembered, so a layout that must know the width before it draws
    // the button (the app bar's tabs) uses the real one; a small button
    // never stands in for those.
    if !small {
        let width = r.rect.width();
        ui.ctx()
            .data_mut(|d| d.insert_temp(icon_button_id(look), width));
    }
    r
}

fn icon_button_id(look: IconLook) -> egui::Id {
    egui::Id::unique(("flatcraft-icon-button-width", look))
}

/// The width of an icon button in `look` as it was last drawn; before the
/// first one, the icon and the button padding.
pub fn icon_button_width(ui: &egui::Ui, look: IconLook) -> f32 {
    ui.ctx()
        .data(|d| d.get_temp(icon_button_id(look)))
        .unwrap_or(ICON_SIZE + 2.0 * ui.spacing().button_padding.x)
}

/// Keyboard shortcuts: the table in [`help::SHORTCUTS`]. On macOS the menu
/// bar owns Undo, Redo and Settings.
fn shortcuts(ctx: &egui::Context, active: u64, actions: &mut Vec<Action>) {
    help::run_shortcuts(ctx, active, actions);
}

/// Draws the whole window into `ui` and runs what the person asked for.
pub fn shell(ui: &mut egui::Ui, app: &mut FlatCraftApp) {
    let ctx = ui.ctx().clone();
    calc::note_keys(&ctx);
    let mut actions = Vec::new();
    app.ui.prepare.end_nudge(&ctx, (app.clock)());
    let (active, open) = {
        let mut s = lock(&app.session);
        // The groups by shape beside what the arrow keys moved arrange now.
        if app.ui.prepare.nudge.is_none() {
            s.settle_moves();
        }
        // A preset edit in Machines may change the knife: Auto-arrange
        // groups arrange again, once per edit.
        s.refresh_arrangements();
        s.forget_closed_picks();
        let open: Vec<u64> = s.docs.iter().map(|d| d.id()).collect();
        (s.doc().id(), open)
    };
    app.ui.number_documents(&open);
    // Typing in a closed document ends with it: nothing is left to send.
    if app
        .ui
        .prepare
        .typing
        .as_ref()
        .is_some_and(|t| !open.contains(&t.doc_id))
    {
        app.ui.prepare.typing = None;
    }
    // A closed document's machine pick goes with it.
    app.ui.cut.last_job.retain(|d, _| open.contains(d));
    app.ui.cut.keep_offers(&open);
    guard_close(&ctx, app);
    refresh_prefs(&ctx, app);
    app.follow_machines_problem(&ctx);
    // One wait budget for the whole frame (long commands and the plan).
    app.frame_deadline = Some(Instant::now() + long::LONG_WAIT);
    app.pump_long();
    // A save the start check or a send ran off the UI thread: the job
    // starts or is followed now.
    app.pump_saves(&ctx);
    // What the save area above Send reads in this frame.
    app.ui.cut.save_busy = app.saver.busy();
    app.ui.cut.offer_on = lock(&app.session).prefs.offer_save;
    app.pump_clipboard();
    app.pump_run_again(&ctx);
    app.pump_save_file(&ctx);
    app.quit_when_saved(&ctx);
    // Jobs takes files saved from now on as this session's.
    let now = app.now_seconds();
    app.ui.jobs.since.get_or_insert(now);
    app.ui.cut.file_busy = app.file_save.busy();
    app.ui.jobs.file_busy = app.file_save.busy();
    app.pump_sends(&ctx);
    app.pump_simulator_sends();
    app.pump_machines();
    app.pump_devices(&ctx);
    app.pump_jobs();
    app.pump_journal(&ctx);
    app.pump_manage(&ctx);
    app.pump_kept_jobs(&ctx);
    app.pump_cut_list(&ctx);
    app.pump_together(&ctx);
    app.take_job_pictures(&ctx);
    app.pump_held_design();
    app.pump_earlier(&ctx);
    app.pump_import_ask();
    // A cut's "How did it go?" waits until no other dialog is open;
    // held-back questions come one after another.
    if !app.ui.outcome_next.is_empty() && !modal_open(app) {
        app.ui.outcome = app.ui.outcome_next.pop_front();
        ctx.request_repaint();
    }
    app.pump_sim_jobs();
    app.follow_wait();
    // The Jobs preview shows the run of the pick; away from Jobs nobody
    // watches, and a playback ends quietly (after its end, if it reached
    // it, said so below).
    if app.ui.workspace == Workspace::Jobs {
        app.follow_sim_pick();
    }
    app.pump_handwriting(&ctx);
    app.pump_start_checks(&ctx);
    // A simulator send ends on a worker: its fold comes here.
    app.fold_sent(&ctx);
    // An import report that waited for its tab shows now that it is open.
    {
        let active = lock(&app.session).doc().id();
        let p = &mut app.ui.prepare;
        p.waiting_reports.retain(|d, _| open.contains(d));
        if let Some(card) = p.waiting_reports.remove(&active) {
            p.report = Some(card);
        }
    }
    // A quit that waited for a long command or for jobs goes on once
    // they are done.
    match &app.ui.unsaved {
        Some(Unsaved::Busy { answered }) if app.at_work().is_none() => {
            let answered = answered.clone();
            app.ui.unsaved = None;
            // The pages of a file or a checked handwriting need the person.
            let news = app.ui.show_settings && app.ui.settings.handwriting.has_news();
            if !news && !app.ui.import_ask.shows() {
                app.ask_next_or_quit(&ctx, answered);
            }
        }
        Some(Unsaved::Jobs { answered }) => {
            let answered = answered.clone();
            // A job that comes in while the question is open (an agent's,
            // say) counts too.
            app.note_quit_jobs();
            if app.unfinished_jobs() == 0 {
                app.jobs_question_settled(&ctx, answered);
            }
        }
        _ => {}
    }
    app.quit_when_stopped(&ctx);
    app.pump_awake();
    app.pump_os_quit(&ctx);
    app.ui.prepare.panels.window_w = ctx.content_rect().width();
    // Before the frame asks whether a dialog is open: a form of Materials
    // is dropped elsewhere.
    app.pump_materials(&ctx, &mut actions);
    app.guard_preset();
    // A dialog keeps the keys: Escape closes or cancels it, and Delete or
    // Cmd+Z must not change the document behind it.
    let modal = modal_open(app);
    // A dialog takes the keys: typing on the canvas ends.
    if modal {
        text_edit::stop_away(&mut app.ui.prepare, &mut actions);
    }
    text_edit::first_in_frame(&ctx, &mut app.ui.prepare, &mut actions);
    if !modal {
        shortcuts(&ctx, active, &mut actions);
    }
    // Keys the menu bar passes on (see `FlatCraftApp::injected`).
    if !app.injected.is_empty() {
        let events = std::mem::take(&mut app.injected);
        ctx.input_mut(|i| i.events.extend(events));
    }
    if dropped_files(&ctx, modal_dialog_open(&app.ui), &mut actions) {
        app.toast(Toast::warning(DROP_LATER));
    }
    let focus_event = |want: bool| {
        ctx.input(|i| {
            i.raw
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::WindowFocused(f) if *f == want))
        })
    };
    let focused = focus_event(true);
    // Another app may copy now: a Copy that missed the clipboard no
    // longer keeps Paste on the objects.
    if focus_event(false) {
        app.sysclip.focus_lost();
    }
    // The last focus event of the frame says where the focus is now.
    if let Some(f) = ctx.input(|i| {
        i.raw.events.iter().rev().find_map(|e| match e {
            egui::Event::WindowFocused(f) => Some(*f),
            _ => None,
        })
    }) {
        app.focused = f;
    }
    // After the focus events: a waiting job in the title, and its one
    // attention request.
    app.pump_attention(&ctx);
    // A notice for a wait the person would miss outside Jobs.
    app.pump_wait_notices();
    // A copy in another app takes the focus away, so a look when it comes
    // back (and when a right-click menu opens) keeps Paste's dims and
    // Paste as... current without a timer.
    if focused || ctx.input(|i| i.pointer.secondary_clicked()) {
        app.sysclip.look();
    }
    if focused {
        app.ui.journal.look_again();
        app.ui.prepare.sources.check_pending = true;
        // Another window may have opened or thrown away a recovered copy.
        home::refresh_recovered(app);
    }

    let workspace = app.ui.workspace;
    // A collapsed Object and Job rail shows the job's state dot from the same
    // plan the Prepare workspace uses, so the two never disagree. `update`
    // builds only when the input changed.
    // Not while an object is dragged or nudged: the dot keeps its last
    // state and the job is built once when the drag or the burst ends.
    let rail_dot = workspace == Workspace::Layout
        && app.ui.prepare.panels.collapsed(rails::SidePanel::Settings)
        && app.ui.prepare.drag.is_none()
        && app.ui.prepare.nudge.is_none();
    // The import report checks again when the document changed, after a
    // drag or a nudge burst ended.
    let report_check = workspace == Workspace::Layout
        && app
            .ui
            .prepare
            .report
            .as_ref()
            .is_some_and(report::ImportCard::wants_check)
        && app.ui.prepare.drag.is_none()
        && app.ui.prepare.nudge.is_none();
    // The kept and waste overlay in Layout reads the plan; not while a
    // drag or a nudge burst changes the document every frame.
    let kept_overlay = workspace == Workspace::Layout
        && (app.ui.prepare.show_kept_waste || app.ui.prepare.keep_pick.is_some())
        && app.ui.prepare.drag.is_none()
        && app.ui.prepare.nudge.is_none();
    // The Auto bridges card's preview plans from the job input.
    let auto_bridges = workspace == Workspace::Layout
        && app
            .ui
            .prepare
            .panel
            .as_ref()
            .is_some_and(|p| p.kind == arrange::PanelKind::AutoBridges);
    // Only a workspace that shows the document takes its snapshot; the
    // Debug panel needs none (it reads the session), so in Jobs it plans
    // nothing.
    let document = workspace.shows_document();
    let wants_job = workspace == Workspace::Prepare
        || kept_overlay
        || auto_bridges
        || (app.ui.show_debug && frame::row(workspace).debug && document)
        || app.ui.troubleshoot.open
        || rail_dot
        || report_check;
    let snap = document.then(|| prepare::snapshot_with(app, &ctx, wants_job));
    // The workers' results are taken on every frame, whatever shows (that
    // of the handwriting before the snapshot, see `pump_handwriting`): a
    // check, plan or simulation that runs when the person goes Home or to
    // Jobs ends there (and Home's pictures behind the other workspaces),
    // so no worker stays busy until its workspace shows again.
    if let Some((doc, rev, input)) = app.ui.prepare.object_hints.poll(&ctx) {
        lock(&app.session).offer_cut_geometry(doc, rev, &input);
    }
    if let Some((ask, found)) = app.ui.prepare.stencil_check.poll(&ctx) {
        app.stencil_found(&ask, found);
    }
    for (doc, rev, input) in app.ui.prepare.bridge_preview.poll(&ctx) {
        lock(&app.session).offer_cut_geometry(doc, rev, &input);
    }
    // A job that waits is dropped when its card is closed.
    let card = app.ui.prepare.panel.as_ref().map(|p| p.kind);
    if card != Some(arrange::PanelKind::Offset) {
        app.ui.prepare.offset_preview.drop_waiting();
    }
    if card != Some(arrange::PanelKind::AutoBridges) {
        app.ui.prepare.bridge_preview.drop_waiting();
    }
    app.ui.prepare.offset_preview.poll();
    if snap.is_none() {
        if let Some((doc, rev, input)) = app.ui.cut.poll(&ctx) {
            lock(&app.session).offer_cut_geometry(doc, rev, &input);
        }
        app.ui.cut.sim.poll(&ctx, &app.session);
        app.ui.prepare.cache.collect();
        // The canvas's cut geometry (Layout's snapshot takes it there).
        if let Some((doc, rev, input)) = app.ui.prepare.cut_view.poll(&ctx) {
            lock(&app.session).offer_cut_geometry(doc, rev, &input);
        }
    }
    if workspace != Workspace::Home {
        app.ui.home.collect(&ctx);
    }
    // The simulation view belongs to Prepare and to the document it opened
    // for: leaving Prepare or switching documents closes it.
    app.ui.cut.keep_sim_view(
        workspace == Workspace::Prepare,
        snap.as_ref().map(|s| s.doc_id),
    );
    // A Simulator job's playback reached its end in the last frame: now
    // it is done, also when the person left Jobs right after (the end was
    // watched; leaving before the end drops it). A job of several steps
    // says so once, after its last step.
    if app.ui.jobs.sim.clock.take_send_done() && app.sim_end_is_news() {
        app.toast(Toast::info(SIMULATED));
    }
    if workspace != Workspace::Jobs {
        app.ui.jobs.sim.end_job_play();
    }
    if let Some(snap) = &snap {
        // A plan that landed this frame was built on the worker; its cut
        // geometry goes back into the document's cache.
        let deadline = app.frame_deadline();
        if let Some((doc, rev, input)) = app.ui.cut.update_until(&ctx, snap, deadline) {
            lock(&app.session).offer_cut_geometry(doc, rev, &input);
        }
        // The simulation view simulates on its own worker (see `simulate`),
        // and so does the quiet quality check of a host job in Prepare.
        let view = workspace == Workspace::Prepare && app.ui.cut.sim_view;
        let host = simulate::mode_of(snap) == Some(flatcraft_engine::simulate::SimMode::Host);
        let active = view || (workspace == Workspace::Prepare && host);
        app.ui
            .cut
            .sim
            .update(&ctx, &app.session, snap, deadline, active, view);
        app.ui.prepare.sheet_kept = cut::sheet_kept_now(&app.ui.cut, snap);
        // The object inspector's hints follow the document and the
        // selection, checked on a worker; not while a drag or a nudge
        // burst changes the document every frame, and not while the Job
        // view hides them (the last check shows meanwhile). A finished
        // check is taken above, on every frame.
        let p = &app.ui.prepare;
        if workspace == Workspace::Layout
            && !p.panels.collapsed(rails::SidePanel::Settings)
            && inspector::shows_objects(p, snap)
            && p.drag.is_none()
            && p.nudge.is_none()
            && !p.object_hints.asked(snap)
        {
            app.ask_object_hints(&ctx, snap);
        }
        // While the Bridge tool is on, the waste its preview reads is
        // worked out on a worker, once per revision.
        if workspace == Workspace::Layout
            && app.ui.prepare.bridge_tool.is_some()
            && !app
                .ui
                .prepare
                .bridge_preview
                .asked(snap.doc_id, snap.doc_rev)
        {
            app.ask_bridge_waste(&ctx, snap);
        }
        if workspace == Workspace::Layout
            && let Some(card) = &mut app.ui.prepare.report
        {
            card.look_at_offer(snap);
            if card.wants_steps(snap) {
                let s = lock(&app.session);
                // Changed since the snapshot: the next frame looks.
                if let Ok(i) = s.doc_index(snap.doc_id)
                    && s.docs[i].revision() == snap.doc_rev
                {
                    card.take_steps(&s.docs[i].document, snap.doc_rev);
                }
            }
        }
        if report_check && let Some(card) = &mut app.ui.prepare.report {
            card.refresh(snap);
            // The "Add bridges" fix comes from a whole check, on the
            // stencil worker.
            let fixes = std::mem::take(&mut card.wants_fixes).then_some(card.doc_id);
            if card.is_empty() {
                app.ui.prepare.report = None;
            }
            // A check that runs or waits gives them too.
            if let Some(doc_id) = fixes
                && !app.ui.prepare.stencil_check.busy()
            {
                app.stencil_ask(doc_id, true);
            }
        }
        // The cut geometry built above (outside the lock) goes back into
        // the document's cache, so the engine and the window share it.
        // Only on a frame that built it: no extra lock otherwise.
        if let Some(Ok(input)) = &snap.job_input
            && input.built_cut_geometry().is_some()
        {
            lock(&app.session).offer_cut_geometry(snap.doc_id, snap.doc_rev, input);
        }
    }
    // The speed joke ends once its clamped value is no longer the speed
    // (reset, undo, an agent, another plotter, material or document). This
    // runs before the widgets, so an attempt made last frame has had its
    // command applied.
    let eleven_gone = match (&app.ui.prepare.speed_eleven, &snap) {
        (Some(e), Some(snap)) => !e.current(snap),
        (Some(_), None) => true,
        (None, _) => false,
    };
    if eleven_gone {
        app.ui.prepare.speed_eleven = None;
    }
    if app.ui.show_debug && frame::row(workspace).debug {
        app.ui.debug.refresh_log(&app.session);
        app.ui.debug.refresh_report(&app.session);
        app.ui.debug.refresh_last_sent(&app.session);
    }
    #[cfg(target_os = "macos")]
    app.refresh_menu(&ctx, snap.as_ref());
    if let Some(snap) = &snap {
        // A typed size or position applies before anything else of this
        // frame (the app bar's actions too), also when its group left the
        // screen.
        let p = &mut app.ui.prepare;
        let prepare = workspace == Workspace::Layout;
        let (tab, inspector) = (p.tab, p.inspector_fields);
        let on_screen = |place| match place {
            prepare::FieldPlace::Ribbon => prepare && tab == prepare::RibbonTab::Layout,
            prepare::FieldPlace::Inspector => prepare && inspector,
        };
        ribbon::finish_pending(&ctx, p, snap, on_screen, &mut actions);
    }
    app_bar::show(ui, app, &mut actions);
    if let (Some(snap), Workspace::Layout) = (&snap, workspace) {
        // Before the ribbon draws: its Settings panel toggle needs to know
        // whether a tool card holds the panel open. A card asked for in
        // the last frame opens now, on the selection made for it.
        if let Some((doc_id, kind)) = app.ui.prepare.open_card.take()
            && doc_id == snap.doc_id
        {
            arrange::open(&mut app.ui.prepare, snap, kind);
        }
        arrange::keep_or_close(&mut app.ui.prepare, snap);
        app.ui.prepare.panels.card_open = app.ui.prepare.panel.is_some();
    }
    app.pump_shapes(&ctx);
    switcher::ribbon(
        ui,
        &mut frame::FrameCx {
            app: &mut *app,
            snap: snap.as_ref(),
            modal,
            actions: &mut actions,
        },
    );
    if workspace != Workspace::Layout {
        // The Trace dialog and the keep picker live in Layout, and so
        // does the Objects filter field: it has no keys elsewhere.
        // Typing on the canvas ends too.
        text_edit::stop_away(&mut app.ui.prepare, &mut actions);
        app.ui.trace = None;
        app.ui.prepare.keep_pick = None;
        app.ui.prepare.objects_filter_keys = false;
        // The object inside belongs to Layout too.
        inside::leave(&mut app.ui.prepare);
    }
    // The clipboard keys, also with a dialog open: a text field in it
    // keeps its own Cut, Copy and Paste.
    if let Some(key) = clipboard::take_key(&ctx) {
        let prepare = snap
            .as_ref()
            .filter(|_| workspace == Workspace::Layout)
            .map(|s| (s, &app.ui.prepare));
        // Typing on the canvas counts as a text field: its words take
        // the clipboard keys.
        match clipboard::route(key, text_keys(&ctx), modal, prepare) {
            clipboard::Route::Text(cmd) => ctx.send_viewport_cmd(cmd),
            clipboard::Route::Objects(key) => {
                if let Some(snap) = &snap {
                    clipboard::run_key(key, snap, &mut app.ui.prepare, &mut actions);
                }
            }
            clipboard::Route::Notice(text) => actions.push(Action::Notice(text)),
            clipboard::Route::Nothing => {}
        }
    }
    // Nothing above changed the workspace: the snapshot was taken for it.
    debug_assert_eq!(app.ui.workspace, workspace);
    frame::show(
        ui,
        &mut frame::FrameCx {
            app: &mut *app,
            snap: snap.as_ref(),
            modal,
            actions: &mut actions,
        },
    );
    app.machines_panel(&ctx);
    app.jobs_panel(&ctx);
    app.journal_asks(&ctx);
    app.ui.debug.window_rect = None;
    if app.ui.show_debug && frame::row(workspace).debug {
        debug::show(&ctx, app, &mut actions);
    }
    if !app.ui.show_debug || !frame::row(workspace).debug {
        // A closed window drops its Undo clear, not the clear.
        app.ui.debug.undo = None;
    }
    if app.ui.show_settings {
        settings_window::show(&ctx, app, &mut actions);
    }
    app.ui.hand_samples.drawn();
    app.machines_workspace(&ctx);
    let now = (app.clock)();
    let t = app.tokens;
    if app.ui.about.open {
        app.ui.about.reduce_motion = (app.reduce_motion)();
    }
    about::show(&ctx, &mut app.ui.about, &t, now, &mut actions);
    match &snap {
        Some(snap) => {
            let t = app.tokens;
            export_dialog::show(&ctx, &mut app.ui.export, snap, &t, &mut actions);
            troubleshoot::show(&ctx, &mut app.ui.troubleshoot, snap, &t, &mut actions);
        }
        None => app.ui.export = None,
    }
    // What was asked for in Materials, and its open form.
    app.materials_workspace(&ctx, &mut actions);
    let session = std::sync::Arc::clone(&app.session);
    let helper_why = |d: &outcome::RatingDialog, index: u32| {
        rated_step::find_logged(&lock(&session), &d.entry, d.loaded.as_deref(), index).err()
    };
    outcome::show(&ctx, &mut app.ui.outcome, &helper_why, &t, &mut actions);
    app.earlier_picker(&ctx);
    app.stop_question(&ctx);
    app.mirror_question(&ctx);
    app.start_check_cards(&ctx);
    app.tell_agent_gone();
    app.skip_settled_quit_question(&ctx);
    unsaved_modal(&ctx, app, &mut actions);
    home::discard_dialog(&ctx, app, &mut actions);
    app.show_import_ask(&ctx);

    app.note_workspace();
    if app.ui.workspace != Workspace::Home {
        // The next visit of Home looks at the recent files again.
        app.ui.home.versions.clear();
    }
    if let Some(users) = app.ui.prepare.panels.take_changed() {
        actions.push(Action::RememberPanels(users));
    }
    if let Some(open) = inspector::blocks::take_changed(&ctx) {
        actions.push(Action::RememberSections(open));
    }
    if let Some(ids) = inspector::blocks::take_hidden_tips(&ctx) {
        actions.push(Action::HideTips(ids));
    }
    // Number fields left with a text they could not read say so.
    for text in calc::take_toasts(&ctx) {
        actions.push(Action::Error(text));
    }
    // What a click changed shows in the menu bar next frame.
    if !actions.is_empty() {
        ctx.request_repaint();
    }
    app.apply(&ctx, actions);
    // After the actions: a Save or a Discard of this frame removes its
    // recovery copy in this frame.
    autosave::pump(app, &ctx);

    // A reveal command that failed after it started (the file manager
    // said no) shows why.
    for why in app.revealer.failures() {
        app.toast(Toast::error(format!("Cannot show the file: {why}")));
    }
    let now = (app.clock)();
    app.check_sources(&ctx, now);
    app.keep_resets_current();
    app.drop_stale_ratings(now);
    // Behind a form of Materials or a question of Machines (Remove, or
    // about a preset) a notice cannot be clicked: its clock stands until the
    // dialog closes, so it does not fade unread.
    let behind = app.ui.materials.form_open()
        || app.ui.manage.remove.is_some()
        || app.ui.manage.add_tool.is_some()
        || app.ui.import_ask.shows()
        || profiles_window::asking(&app.ui.profiles);
    for t in &mut app.ui.toasts {
        t.set_behind(behind, now);
    }
    let next = toasts::prune(&mut app.ui.toasts, now);
    let reduce = !app.ui.toasts.is_empty() && (app.reduce_motion)();
    let t = app.tokens;
    let main = frame::row(app.ui.workspace).main;
    let place = main.toast_place(app, &ctx);
    let place = place.map(|mut p| {
        p.debug = app.ui.debug.window_rect;
        p
    });
    // Home has no canvas: the notices keep left of the Machines rail.
    let right_free = if main == frame::MainView::Home {
        app.ui
            .machines
            .rail
            .map_or(0.0, |r| (ctx.content_rect().right() - r.left()).max(0.0))
    } else {
        0.0
    };
    // Behind a dialog the notices take no keys: Enter on a button that
    // had the keyboard before the dialog opened presses nothing.
    // The Trace window stands beside the document, not over it: the
    // notices keep their keys and clicks while it is open.
    toasts::set_behind_dialog(&ctx, notices_behind(&app.ui));
    let events = toasts::show(&ctx, &mut app.ui.toasts, &t, now, reduce, place, right_free);
    if app.ui.toasts.iter().any(|t| {
        matches!(
            t.action,
            Some(toasts::ToastAction::Rate { .. } | toasts::ToastAction::ChangeRating { .. })
        )
    }) && let Some(top) = ctx.memory(|m| m.top_modal_layer())
    {
        // A rating note never sits over a dialog (the Stop question, a
        // quit question): egui raises the stack when it shows up, so the
        // dialog on top goes back above it and keeps its clicks.
        ctx.move_to_top(top);
    }
    // Repaint often only while a countdown ring moves; otherwise when the
    // next toast expires.
    if !reduce && app.ui.toasts.iter().any(Toast::running) {
        ctx.request_repaint_after(Duration::from_millis(33));
    } else if let Some(next) = next {
        ctx.request_repaint_after(next);
    }
    for e in events {
        match e {
            toasts::Event::Reveal(file) => app.apply(&ctx, vec![Action::Reveal(file)]),
            toasts::Event::Close(id) => app.ui.toasts.retain(|t| t.id != id),
            toasts::Event::Action(_, toasts::ToastAction::ShowFile { file, .. }) => {
                app.apply(&ctx, vec![Action::Reveal(file)]);
                ctx.request_repaint();
            }
            toasts::Event::Action(_, toasts::ToastAction::PickFolder(job)) => {
                app.sends.ask_first(job);
                ctx.request_repaint();
            }
            toasts::Event::Action(_, toasts::ToastAction::ShowJob(job)) => {
                app.show_job(job);
                ctx.request_repaint();
            }
            toasts::Event::Rate {
                toast,
                entry,
                step,
                pick,
            } => {
                match pick {
                    toasts::RatePick::Result(result) => {
                        app.rate_in_toast(toast, &entry, step, result)
                    }
                    toasts::RatePick::More => app.rate_in_dialog(toast, &entry),
                }
                ctx.request_repaint();
            }
            toasts::Event::Action(toast, toasts::ToastAction::Rate { entry, .. })
            | toasts::Event::ChangeRating { toast, entry } => {
                app.rate_in_dialog(toast, &entry);
                ctx.request_repaint();
            }
            toasts::Event::Action(_, toasts::ToastAction::ChangeRating { .. }) => {}
            toasts::Event::Action(id, toasts::ToastAction::RestoreEntries { ids }) => {
                app.ui.toasts.retain(|t| t.id != id);
                let put = lock(&app.session).restore_cut_entries(&ids);
                if let Err(e) = put {
                    app.toast(Toast::error(format!("{}{e}", journal::PUT_BACK_FAILED)));
                }
                ctx.request_repaint();
            }
            toasts::Event::Action(toast, toasts::ToastAction::UndoRemove { id }) => {
                app.undo_remove(toast, &id);
                ctx.request_repaint();
            }
            toasts::Event::Action(toast, toasts::ToastAction::OpenJobs) => {
                app.open_cut_list(toast);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::ToolBack { machine, was, .. }) => {
                app.put_tool_back(id, &machine, *was);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::BladeBack { machine, set }) => {
                app.take_blade_back(id, &machine, &set);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::ChangeBlade { machine, tool }) => {
                app.change_blade(id, &machine, tool);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::PickBlade { machine }) => {
                app.pick_blade_of(id, &machine);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::AskBlade { machine }) => {
                app.ask_blade_again(id, &machine);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, back @ toasts::ToastAction::PresetBack { .. }) => {
                app.preset_back(id, back);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::ValuesBack { before, after, .. }) => {
                app.values_back(id, &before, &after);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::ShowTip { id: tip }) => {
                app.ui.toasts.retain(|t| t.id != id);
                app.show_tip(&ctx, tip);
                ctx.request_repaint();
            }
            toasts::Event::Action(id, toasts::ToastAction::ShowHint { doc_id, hint }) => {
                app.ui.toasts.retain(|t| t.id != id);
                app.show_hint(doc_id, hint);
                ctx.request_repaint();
            }
            toasts::Event::Action(
                id,
                ref action @ (toasts::ToastAction::Undo {
                    doc_id, revision, ..
                }
                | toasts::ToastAction::OwnPlaces {
                    doc_id, revision, ..
                }),
            ) => {
                // An OK of Arrange once that waits is the last step, as for
                // Undo: only that is taken back, and the notice stays.
                let is_undo = matches!(action, toasts::ToastAction::Undo { .. });
                if is_undo && app.ui.prepare.shape_preview.take_back(doc_id) {
                    ctx.request_repaint();
                    continue;
                }
                // Only while nothing else changed: an agent's step may have
                // landed since the frame drew the button.
                let current = {
                    let s = lock(&app.session);
                    s.doc_index(doc_id).ok().map(|i| s.docs[i].revision())
                };
                // The own places come at the first click. An OK that waits was
                // for the places before: the card stays and shows the new ones.
                if !is_undo && current == Some(revision) {
                    app.ui.prepare.shape_preview.take_back(doc_id);
                }
                let (mut again, mut places) = (None, Vec::new());
                if let Some(t) = app.ui.toasts.iter_mut().find(|t| t.id == id)
                    && let Some(toasts::ToastAction::OwnPlaces {
                        after, split, back, ..
                    }) = t.action.take()
                {
                    t.detail = after;
                    again = split;
                    places = back;
                }
                // The notice names the change it takes back, so its Undo
                // works in every workspace (the app bar's does not).
                if current == Some(revision) && !places.is_empty() {
                    app.pages_to_own_places(doc_id, &places, again);
                } else if current == Some(revision) {
                    app.execute("edit.undo", json!({ "doc_id": doc_id }));
                    // A colour split lies on top of the arranging: it was
                    // just taken back, the next step is the arranging, and
                    // the split runs again on the files' own places.
                    if let Some(params) = again {
                        app.execute("edit.undo", json!({ "doc_id": doc_id }));
                        app.split_again(doc_id, params);
                    }
                }
                ctx.request_repaint();
            }
        }
    }
    if app.agent {
        // Keeps the agent pill current.
        ctx.request_repaint_after(Duration::from_secs(1));
    }
    app.note_place();
    app.frame_deadline = None;
}

impl FlatCraftApp {
    /// Runs a colour split again that was taken back for the arranging.
    fn split_again(&mut self, doc_id: u64, params: Value) {
        self.run_long(long::LongJob {
            work: long::Work::Command {
                doc_id: Some(doc_id),
                command: "object.split_by_colour",
                params,
            },
            then: long::Then::Command {
                doc_id: Some(doc_id),
            },
        });
    }

    /// Moves imported objects back to where their files have them, one undo step
    /// of its own: their arranging and their import are one, so an Undo would
    /// take the pages away. A colour split that lies on top (`split`) runs
    /// again on the places of the file.
    fn pages_to_own_places(
        &mut self,
        doc_id: u64,
        places: &[(u64, f64, f64)],
        split: Option<Value>,
    ) {
        if split.is_some() {
            self.execute("edit.undo", json!({ "doc_id": doc_id }));
        }
        let moved = {
            let mut s = lock(&self.session);
            flatcraft_engine::unlocked::to_own_places(&mut s, doc_id, places)
        };
        if let Err(e) = moved {
            self.toast(Toast::error(person_text(&e)));
        }
        if let Some(params) = split {
            self.split_again(doc_id, params);
        }
    }

    /// The menu bar's actions that may run now. The menu lives outside
    /// egui, so a dialog does not block it: while one is open (see
    /// [`modal_open`]) only Quit goes through, which asks about unsaved
    /// changes itself.
    pub fn menu_gate(&self, actions: Vec<Action>) -> Vec<Action> {
        self.menu_gate_with(actions, false)
    }

    /// [`Self::menu_gate`], knowing whether a text field has the keyboard.
    /// The Edit items then act on that field only (a dialog's name field,
    /// say), never on the document, so they go through a dialog too.
    pub fn menu_gate_with(&self, actions: Vec<Action>, text_focused: bool) -> Vec<Action> {
        if !modal_open(self) {
            return actions;
        }
        actions
            .into_iter()
            .filter(|a| match a {
                Action::Quit => true,
                Action::Menu(cmd) => text_focused && cmd.edits_text(),
                _ => false,
            })
            .collect()
    }
}

/// A dialog that owns the keyboard is open: About, Settings, a form of Materials, Trace, Rename, Export, unsaved
/// changes, a question about a preset,
/// or the "How did it go?" question: while one is open, "How did it go?"
/// after a cut, the Stop question and the folder picker wait. The Trace
/// window counts too.
/// The tool cards and the start check cards in Jobs are not dialogs.
pub fn modal_open(app: &FlatCraftApp) -> bool {
    app.ui.trace.is_some() || modal_dialog_open(&app.ui)
}

/// True when a dialog stands over the notices: they take no keys and no
/// clicks then. The Trace window stands beside the document, not over it,
/// and keeps them usable.
pub(crate) fn notices_behind(ui: &UiState) -> bool {
    modal_dialog_open(ui)
}

/// [`modal_open`] without the Trace window.
fn modal_dialog_open(ui: &UiState) -> bool {
    ui.about.open
        || ui.show_settings
        || ui.prepare.rename.is_some()
        || ui.prepare.reload_ask.is_some()
        || ui.unsaved.is_some()
        || ui.export.is_some()
        || ui.troubleshoot.open
        || ui.outcome.is_some()
        || ui.machines.stop.is_some()
        || ui.jobs.together.asking()
        || ui.earlier.picking()
        || ui.manage.remove.is_some()
        || ui.manage.add_tool.is_some()
        || ui.materials.form_open()
        || ui.home.discard.is_some()
        || ui.import_ask.shows()
        || profiles_window::asking(&ui.profiles)
}

/// Keeps the window open while documents have unsaved changes or words for
/// handwriting that are not written, a long
/// command runs or jobs are not finished: a close request (the window's
/// close button, Alt+F4) is cancelled
/// and the window asks. Once the person chose to quit
/// (`UiState::closing`), the close goes ahead. Runs in `logic` (also while
/// the window is hidden) and in [`shell`].
pub fn guard_close(ctx: &egui::Context, app: &mut FlatCraftApp) {
    if !ctx.input(|i| i.viewport().close_requested()) {
        return;
    }
    // Notes typed in Materials and not left yet are saved, whatever the
    // answers are. When that fails the window stays, once, with the reason.
    if app.notes_hold_the_window(ctx) {
        app.ui.closing = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        return;
    }
    if app.ui.closing {
        return;
    }
    // The jobs are stopping for a quit, or a file is being written: the
    // window closes by itself.
    if app.ui.quit_after_stop.is_some() || app.file_save.quitting() {
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        return;
    }
    let dirty = app.dirty_docs();
    let busy = app.at_work().is_some();
    let jobs = app.unfinished_jobs() > 0;
    let words = !app.docs_with_words(&[]).is_empty();
    if dirty.is_empty() && !words && !busy && !jobs {
        if app.file_save.writing() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            app.close_window(ctx);
            return;
        }
        // The window closes now: a machine's name or a tool's value typed
        // and not left yet counts, as it does when Machines is left.
        app.store_typed_name();
        app.store_typed_tool();
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
    if dirty.is_empty() {
        if app.ui.unsaved.is_none() {
            if words {
                app.ui.unsaved = Some(Unsaved::QuitWords {
                    answered: Vec::new(),
                });
            } else if busy {
                app.ui.unsaved = Some(Unsaved::Busy {
                    answered: Vec::new(),
                });
            } else {
                app.ask_about_jobs(Vec::new(), false);
            }
        }
    } else if !matches!(app.ui.unsaved, Some(Unsaved::Quit { .. })) {
        app.ui.unsaved = Some(Unsaved::Quit {
            asking: dirty[0],
            answered: Vec::new(),
        });
    }
}

/// The cards of the unsaved-changes dialog's buttons.
pub const SAVE_HINT: &str = "Saves the changes to the project file, then goes on.";
pub const DONT_SAVE_HINT: &str =
    "Throws away the changes since the last save and goes on. This cannot be undone.";
pub const KEEP_OPEN_HINT: &str = "Stops here and keeps the document open with its changes.";
/// One more line in the save question: words that no save keeps.
pub const WORDS_NOT_SAVED: &str =
    "New words for handwriting are not written yet. Saving does not keep them.";
/// The question about such words in a project that is saved.
pub const CLOSE_WORDS: &str = "Close {name} without your new words?";
/// The same for quitting with several projects.
pub const QUIT_WORDS: &str = "Quit without your new words?";
/// Its buttons and their cards.
pub const CLOSE_ANYWAY: &str = "Close anyway";
pub const KEEP_OPEN: &str = "Keep open";
pub const CLOSE_ANYWAY_HINT: &str = "Closes and forgets the words. This cannot be undone.";
pub const KEEP_OPEN_WORDS_HINT: &str =
    "Stops here. Press Apply in the Handwriting section to write the words.";
/// Somebody else closed a project with such words.
pub const WORDS_CLOSED: &str =
    "A project was closed, and its new words for handwriting are gone. They were not written yet.";
/// The cards of "Quit while FlatCraft is still working?".
pub const QUIT_BUSY_HINT: &str = "Quits FlatCraft now. The work that still runs is lost.";
pub const STAY_BUSY_HINT: &str = "Keeps FlatCraft open, so you go on working. Nothing quits.";
/// The title of the question before quitting with jobs that are not
/// finished.
pub const QUIT_JOBS_TITLE: &str = "Quit FlatCraft?";
/// The cards of "Quit FlatCraft?" with jobs.
pub const QUIT_JOBS_HINT: &str =
    "Stops the running job where it is, drops the queued jobs and quits FlatCraft.";
pub const KEEP_WORKING_HINT: &str = "Keeps FlatCraft open. The jobs go on, and nothing is stopped.";
/// How long "Quit anyway" waits for a running step to stop before the
/// window closes anyway.
pub const QUIT_STOP_WAIT: Duration = Duration::from_secs(5);

/// The notice while "Quit anyway" waits for the running step to stop.
pub const QUIT_STOPPING: &str =
    "Stopping... FlatCraft quits once the machine has stopped, in 5 seconds at most.";
/// [`QUIT_STOPPING`] while FlatCraft watched a plotter cut: quitting
/// stops the sending, not the plotter.
pub const QUIT_STOPPING_WATCH: &str = "Stopping... FlatCraft quits once nothing more is being sent, in 5 seconds at most. The plotter goes on with what it already has.";

/// The notice when a job failed or stopped while "Quit FlatCraft?" was
/// open: the quit does not go on by itself.
pub const QUIT_HELD_BACK: &str =
    "A job did not finish, so FlatCraft stays open. Have a look before you quit.";

/// The line "Quit FlatCraft?" adds while a plotter over USB has its whole
/// job and FlatCraft watches it cut: quitting cannot stop that.
pub const QUIT_WATCH_LINE: &str =
    "The plotter goes on with what it already has. FlatCraft asks about it at the next start.";
/// The card of "Quit anyway" while FlatCraft watches a plotter cut.
pub const QUIT_WATCH_HINT: &str = "Stops what is still being sent, drops the queued jobs and quits. A plotter that has its whole job goes on.\nOnly its touchscreen or its power switch stops it.";

/// The line of "Quit FlatCraft?" for `n` jobs that are not finished while
/// FlatCraft watches a plotter cut ([`QUIT_WATCH_LINE`] follows).
pub fn quit_watch_jobs_line(n: usize) -> String {
    format!(
        "{} not finished. What is still being sent stops, and queued jobs are dropped.",
        jobs_are(n)
    )
}

/// "1 job is" or "<n> jobs are".
fn jobs_are(n: usize) -> String {
    match n {
        1 => "1 job is".to_string(),
        n => format!("{n} jobs are"),
    }
}

/// The line of "Quit FlatCraft?" for `n` jobs that are not finished.
pub fn quit_jobs_line(n: usize) -> String {
    format!(
        "{} not finished. A running job stops, and queued jobs are dropped.",
        jobs_are(n)
    )
}

/// The unsaved-changes dialog: "Save changes to <name>?" with Don't
/// Save, Cancel and Save, for closing a document and, one document after
/// the other, for quitting.
fn unsaved_modal(ctx: &egui::Context, app: &mut FlatCraftApp, actions: &mut Vec<Action>) {
    let Some(asked) = app.ui.unsaved.clone() else {
        return;
    };
    let d = unsaved_dialog(app, &asked);
    if d.quiet {
        // Its quiet moment ends by the clock, not by an event.
        ctx.request_repaint_after(Duration::from_millis(50));
    }
    let t = app.tokens;
    if let Some(answer) = d.show(ctx, &t, |_| {}) {
        let choice = match answer {
            dialog::Answer::Primary => UnsavedChoice::Save,
            dialog::Answer::Secondary => UnsavedChoice::Discard,
            dialog::Answer::Cancel => UnsavedChoice::Cancel,
        };
        actions.push(Action::Unsaved(asked, choice));
    }
}

/// The dialog of an unsaved-changes question.
pub fn unsaved_dialog(app: &FlatCraftApp, asked: &Unsaved) -> dialog::Dialog {
    use dialog::{Dialog, Kind};
    let doc = match asked {
        Unsaved::Busy { .. } => {
            let note = app.at_work().unwrap_or_else(|| "Working...".into());
            return Dialog::new(
                "unsaved",
                Kind::Warning,
                "Quit while FlatCraft is still working?",
            )
            .body(format!("FlatCraft is still at it: {note}"))
            .body("FlatCraft quits by itself when it is done, unless it needs you. If you quit now, that work is lost.")
            .secondary("Quit anyway", false)
            .secondary_hint(QUIT_BUSY_HINT)
            .cancel_hint(STAY_BUSY_HINT);
        }
        Unsaved::Jobs { .. } => {
            // "Keep working" is the default: Enter, Escape and a click
            // outside keep the app open, and "Quit anyway" takes the focus
            // never, only a click. The keyboard preference of the start
            // check does not apply here.
            let quiet = app.ui.jobs_question_since.and_then(|at| {
                start_check::QUIET
                    .checked_sub((app.clock)().saturating_duration_since(at))
                    .filter(|d| !d.is_zero())
            });
            // A plotter over USB that has its whole job cuts on: quitting
            // cannot stop it, so the dialog does not say it would.
            let watching = app.watching_a_plotter();
            let d = Dialog::new("unsaved", Kind::Warning, QUIT_JOBS_TITLE).quiet(quiet.is_some());
            let d = if watching {
                d.body(quit_watch_jobs_line(app.unfinished_jobs()))
                    .body(QUIT_WATCH_LINE)
            } else {
                d.body(quit_jobs_line(app.unfinished_jobs()))
            };
            return d
                .body("If they all finish well, FlatCraft quits by itself.")
                .primary("Quit anyway")
                .primary_hint(if watching {
                    QUIT_WATCH_HINT
                } else {
                    QUIT_JOBS_HINT
                })
                .cancel("Keep working")
                .cancel_hint(KEEP_WORKING_HINT)
                .safe_default();
        }
        Unsaved::CloseWords(doc) => return app.words_dialog(&[*doc], false),
        Unsaved::QuitWords { answered } => {
            return app.words_dialog(&app.docs_with_words(answered), true);
        }
        Unsaved::Close(doc_id) => *doc_id,
        Unsaved::Quit { asking, .. } => *asking,
    };
    let name = app.doc_name(doc);
    let mut d = Dialog::new("unsaved", Kind::Warning, format!("Save changes to {name}?"))
        .about(doc)
        .body(format!(
            "{name} has unsaved changes. If you don't save, they are lost."
        ))
        .secondary("Don't Save", true)
        .secondary_hint(DONT_SAVE_HINT)
        .primary("Save")
        .primary_hint(SAVE_HINT)
        .cancel_hint(KEEP_OPEN_HINT);
    if app.words_left(doc) > 0 {
        d = d.body(WORDS_NOT_SAVED);
    }
    if let Unsaved::Quit { asking, answered } = asked {
        // One more line at most: how many follow.
        let more = app
            .dirty_docs()
            .into_iter()
            .filter(|d| d != asking && !app.still_answered(answered, *d))
            .count();
        let line = match more {
            0 => None,
            1 => Some("1 more document has unsaved changes.".to_string()),
            n => Some(format!("{n} more documents have unsaved changes.")),
        };
        if let Some(line) = line {
            d = d.body(line);
        }
    }
    d
}

/// Picks up preferences another FlatCraft process stored (at most once a
/// second, see `Session::refresh_prefs`), applies the theme of the
/// session's preferences when the colours differ (also after
/// `Session::update_prefs` read back another window's theme) and shows a
/// warning about a broken preferences file as a toast.
fn refresh_prefs(ctx: &egui::Context, app: &mut FlatCraftApp) {
    let now = (app.clock)();
    let (theme, warning, tips, distance) = {
        let mut s = lock(&app.session);
        s.refresh_prefs(now);
        groups::set_always_full(
            ctx,
            s.prefs.hover_cards == flatcraft_engine::prefs::HoverCards::AlwaysFull,
        );
        // Also after `Session::update_prefs` read back another window's.
        let tips = (s.prefs.hidden_tips != app.tips_seen).then(|| s.prefs.hidden_tips.clone());
        // A theme staged in the Settings window shows while it is open.
        let theme = app.ui.settings.preview_theme.unwrap_or(s.prefs.theme);
        let change = (app.distance_seen, s.prefs.object_distance());
        arrange::follow_distance(&mut app.ui.prepare, change, &s.prefs.tool_cards);
        (theme, s.take_prefs_warning(), tips, change.1)
    };
    let was = std::mem::replace(&mut app.distance_seen, distance);
    if was != distance {
        app.ui.jobs.together.follow_distance();
    }
    if let Some(tips) = tips {
        follow_tips(ctx, app, tips);
    }
    // Every frame: with System the egui input carries the live appearance
    // of the operating system, and the colours follow it.
    let tokens = Tokens::for_theme(theme, ctx.system_theme());
    let follow = theme == Theme::System;
    if tokens != app.tokens || follow != app.follows_system {
        app.tokens = tokens;
        app.follows_system = follow;
        theme::apply(ctx, &app.tokens, follow);
    }
    if let Some(w) = warning {
        app.toast(Toast::warning(w));
    }
}

/// The tips and kinds of hint hidden in the preferences changed: this
/// window, and Settings if it is open, follow.
fn follow_tips(
    ctx: &egui::Context,
    app: &mut FlatCraftApp,
    tips: std::collections::BTreeSet<String>,
) {
    let hidden = tips.difference(&app.tips_seen).cloned().collect();
    let shown = app.tips_seen.difference(&tips).cloned().collect();
    app.ui.settings.tips_stored(&hidden, true);
    app.ui.settings.tips_stored(&shown, false);
    inspector::blocks::seed_tips(ctx, tips.clone());
    app.tips_seen = tips;
}

/// Files dropped on the window this frame become one action; while files
/// hover over the window, a hint says what dropping does. While a dialog is
/// open (`modal`) they would go into the design behind it: none is taken, and
/// the answer is true when there were some.
fn dropped_files(ctx: &egui::Context, modal: bool, actions: &mut Vec<Action>) -> bool {
    let (dropped, hovering) = ctx.input(|i| {
        let dropped: Vec<PathBuf> = i
            .raw
            .dropped_files
            .iter()
            .map(|f| f.path().to_path_buf())
            .collect();
        (dropped, !i.raw.hovered_files.is_empty())
    });
    let refused = modal && !dropped.is_empty();
    if !dropped.is_empty() && !modal {
        actions.push(Action::Dropped(dropped));
    }
    if hovering {
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("flatcraft-drop-hint"),
        ));
        let rect = ctx.content_rect();
        painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(170));
        // The window is dark under it in both themes.
        let ink = Tokens::dark().text;
        let font = fonts::medium(metrics::TEXT_DISPLAY);
        let hint = if modal { DROP_LATER } else { DROP_HINT };
        let mut job = egui::text::LayoutJob::simple(hint.into(), font, ink, f32::INFINITY);
        job.halign = egui::Align::Center;
        let galley = painter.layout_job(job);
        let top = rect.center().y - galley.size().y / 2.0;
        painter.galley(egui::pos2(rect.center().x, top), galley, ink);
    }
    refused
}

/// Files were dropped, or are held, over an open dialog.
pub const DROP_LATER: &str = "Close the open window first, then drop the files again.";

/// What the window says while files are held over it.
const DROP_HINT: &str =
    "Drop it! SVG, PDF, Illustrator, DXF and picture files\nare imported, projects open.";

/// Layout's keys, unless a text field (or another widget) has the
/// keyboard or a menu is open (Escape closes that first): Cmd+A (Ctrl+A)
/// selects every visible object, Cmd+I imports, Cmd+D duplicates the
/// selection, the arrow keys nudge it (see [`canvas::nudge_keys`]), Delete
/// removes it and Escape clears it (or closes an open tool card). The
/// keys come from [`help::SHORTCUTS`].
fn prepare_keys(
    ctx: &egui::Context,
    snap: &prepare::Snapshot,
    st: &mut prepare::PrepareState,
    now: Instant,
    actions: &mut Vec<Action>,
) {
    if ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx) {
        return;
    }
    // Escape in another text field (the search box) only leaves it: egui
    // dropped its focus, the panel and the selection stay. In the Objects
    // filter it also clears the filter, and only that.
    if st.text_focus_elsewhere && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        if st.objects_filter_keys {
            st.objects_filter = None;
        }
        return;
    }
    // Escape on an open list (a ribbon group's list) only closes it: egui
    // closed it before this runs, so the last frame says it was open.
    if st.popup_was_open && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        return;
    }
    // Escape while the frame tool waits for a frame cancels it: nothing
    // is made, the selection stays.
    if st.frame_tool.is_some() && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        st.frame_tool = None;
        canvas_snap::forget(st);
        return;
    }
    // Escape while the Text tool waits for its click leaves it: the
    // canvas goes back to selecting, the selection stays.
    if st.text_tool && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        text_edit::end_tool(st);
        return;
    }
    // So it does with the Handwriting tool.
    if st.handwriting_tool && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        handwriting::tool::leave(st);
        return;
    }
    // Escape with the Bridge tool on drops the line being drawn, and a
    // second one leaves the tool; the selection stays. Enter ends the
    // line and makes its bridge.
    if st.bridge_tool.is_some() {
        if help::pressed(ctx, help::PrepareKey::ClearSelection) {
            bridge_tool::escape(st);
            return;
        }
        if st
            .bridge_tool
            .as_ref()
            .is_some_and(|d| !d.points.is_empty())
            && help::pressed(ctx, help::PrepareKey::EnterObject)
        {
            bridge_tool::finish(snap, st, actions);
            return;
        }
    }
    // Escape with a shape tool on drops the shape being drawn, or leaves
    // the tool: the canvas goes back to selecting, the selection stays.
    if st.shape_tool.is_some() && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        shape_tool::escape(st);
        return;
    }
    // Escape during a frame resize cancels it: the release commits
    // nothing, the selection stays.
    if matches!(st.drag, Some(prepare::Drag::FrameSize { .. }))
        && help::pressed(ctx, help::PrepareKey::ClearSelection)
    {
        st.drag = None;
        return;
    }
    // Escape while a box or lasso is drawn cancels it: the selection
    // stays as it was. A lasso of the Lasso tool also goes back to the
    // Select tool, in the same press.
    if matches!(st.drag, Some(prepare::Drag::Frame { .. }))
        && help::pressed(ctx, help::PrepareKey::ClearSelection)
    {
        st.drag = None;
        st.select_tool = prepare::SelectTool::Select;
        return;
    }
    // While the keep picker is on, Escape cancels it and the other keys
    // wait: the selection it works on must not change under it.
    if st.keep_pick.is_some() {
        if help::pressed(ctx, help::PrepareKey::ClearSelection) {
            st.keep_pick = None;
        }
        return;
    }
    // Escape closes an open tool card first, and changes nothing. One
    // press is enough while a panel field has the keys: egui drops the
    // focus on Escape before this runs.
    if st.panel.is_some() && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        st.panel = None;
        st.shape_preview.stop();
        return;
    }
    // Then Escape takes the Job panel shown over a selection back to the
    // selection, and changes nothing else.
    if inspector::job_over_selection(st, snap)
        && help::pressed(ctx, help::PrepareKey::ClearSelection)
    {
        st.inspector = inspector::InspectorView::Selection;
        return;
    }
    // A new handwriting waits at its marker: Escape takes it off the mat
    // when nothing was typed.
    if st.select_tool == prepare::SelectTool::Select
        && st.handwriting.waiting(snap).is_some()
        && help::pressed(ctx, help::PrepareKey::ClearSelection)
    {
        handwriting::tool::escape(st, snap, actions);
        return;
    }
    // The Select/Lasso toggle; Escape takes the Lasso tool back to Select.
    // Either key also leaves the Text, Handwriting, Bridge and shape tools.
    if help::pressed(ctx, help::PrepareKey::LassoTool) {
        st.select_tool = prepare::SelectTool::Lasso;
        text_edit::end_tool(st);
        handwriting::tool::leave(st);
        bridge_tool::end(st);
        shape_tool::end(st);
        return;
    }
    if help::pressed(ctx, help::PrepareKey::SelectTool)
        || (st.select_tool == prepare::SelectTool::Lasso
            && help::pressed(ctx, help::PrepareKey::ClearSelection))
    {
        st.select_tool = prepare::SelectTool::Select;
        text_edit::end_tool(st);
        handwriting::tool::leave(st);
        bridge_tool::end(st);
        shape_tool::end(st);
        return;
    }
    // B starts the Bridge tool, as T the Text tool.
    if help::pressed(ctx, help::PrepareKey::BridgeTool) {
        let bridge = tools::by_act(tools::Act::Bridge);
        if bridge.blocked(snap).is_none() {
            bridge_tool::start(st);
        }
        return;
    }
    // T starts the Text tool (not while a field has the keys: they
    // returned above).
    if help::pressed(ctx, help::PrepareKey::TextTool) {
        let text = tools::by_act(tools::Act::Text);
        if text.blocked(snap).is_none() {
            text_edit::start_tool(st);
        }
        return;
    }
    // N, R, E, P, S and H start the shape tools, as T the Text tool.
    for kind in flatcraft_core::basic_shape::BasicKind::ALL {
        if help::pressed(ctx, help::PrepareKey::ShapeTool(kind)) {
            if tools::by_act(tools::Act::Shape(kind))
                .blocked(snap)
                .is_none()
            {
                shape_tool::start(st, snap, kind, actions);
            }
            return;
        }
    }
    // Escape inside an object leaves it at once; the object stays
    // selected, and the next Escape leaves its group.
    if st.inside.is_some() && help::pressed(ctx, help::PrepareKey::ClearSelection) {
        inside::leave(st);
        return;
    }
    // Alt+1 to Alt+9 make a step active, Alt+0 shows all steps at full
    // strength or dims the others again (with one step it changes
    // nothing on the mat).
    for n in 1..=9u8 {
        if help::pressed(ctx, help::PrepareKey::ActivateStep(n)) {
            if let Some(step) = snap.steps.get(usize::from(n) - 1)
                && !step.active
            {
                actions.push(Action::run(
                    snap.doc_id,
                    "steps.show",
                    json!({ "id": step.id, "active": true }),
                ));
            }
            return;
        }
    }
    if help::pressed(ctx, help::PrepareKey::AllSteps) {
        st.all_steps_shown = !st.all_steps_shown;
        return;
    }
    let select_all = help::pressed(ctx, help::PrepareKey::SelectAll);
    if select_all {
        if !inside::select_all(st, snap) {
            actions.push(context_menu::select_all_action(snap));
        }
        return;
    }
    if help::pressed(ctx, help::PrepareKey::Import) {
        actions.push(Action::Import {
            doc_id: snap.doc_id,
        });
        return;
    }
    if snap.selection.is_empty() {
        return;
    }
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    // A whole Auto-arrange group of one object is named by its id.
    let named = auto_group::named_ids(snap, &ids);
    // Enter goes inside the one selected object (Edit shapes), or types
    // in the one selected text or handwriting with the caret at the end.
    // Not while a text field had the keys last frame: its Enter only
    // commits it.
    if st.inside.is_none()
        && st.panel.is_none()
        && !st.text_focus_elsewhere
        && ids.len() == 1
        && help::pressed(ctx, help::PrepareKey::EnterObject)
    {
        if snap.object(ids[0]).is_some_and(|o| o.text.is_some()) {
            text_edit::start_at_end(st, snap, ids[0], actions);
        } else if snap.object(ids[0]).is_some_and(|o| o.handwriting.is_some()) {
            handwriting::open_words(st, ids[0]);
        } else if let Ok(id) = inside::can_enter(snap, &ids) {
            inside::enter(st, snap.doc_id, id, Vec::new());
        }
        return;
    }
    // Copies are made of whole objects: not inside one.
    if help::pressed(ctx, help::PrepareKey::Duplicate) {
        if st.inside.is_none() {
            actions.push(ribbon::duplicate_action(snap.doc_id, &named));
        }
        return;
    }
    // Shift+Cmd+G first: Cmd+G must not take it.
    for (key, act) in [
        (help::PrepareKey::Ungroup, tools::Act::Ungroup),
        (help::PrepareKey::Group, tools::Act::Group),
    ] {
        if help::pressed(ctx, key) {
            let t = tools::by_act(act);
            if t.blocked(snap).is_none() {
                actions.push(if act == tools::Act::Group {
                    tools::group_action(snap.doc_id, &named)
                } else {
                    tools::ungroup_action(snap.doc_id, &named)
                });
            }
            return;
        }
    }
    // The stacking order, Shift variants first: Cmd+] must not take
    // Shift+Cmd+].
    for (key, to) in [
        (help::PrepareKey::BringToFront, ReorderTo::Front),
        (help::PrepareKey::SendToBack, ReorderTo::Back),
        (help::PrepareKey::BringForward, ReorderTo::Forward),
        (help::PrepareKey::SendBackward, ReorderTo::Backward),
    ] {
        if help::pressed(ctx, key) {
            if tools::by_act(tools::Act::Order(to)).blocked(snap).is_none() {
                actions.push(tools::reorder_action(snap.doc_id, &named, to));
            }
            return;
        }
    }
    canvas::nudge_keys(ctx, snap, st, now, actions);
    let delete = help::pressed(ctx, help::PrepareKey::Delete);
    let escape = help::pressed(ctx, help::PrepareKey::ClearSelection);
    if delete {
        actions.extend(ribbon::delete_action(snap, &named));
    } else if escape {
        // Inside a group, Escape leaves it: the whole group is selected.
        let ids = canvas::leave_group(snap, st).unwrap_or_default();
        actions.push(Action::run(
            snap.doc_id,
            "object.select",
            json!({ "ids": ids }),
        ));
    }
}

/// A text field has the keys, or the words typed on the canvas do
/// (`text_edit`): the keys that edit text go to them.
pub fn text_keys(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused() || text_edit::has_keys(ctx)
}

/// A text field has the keys and it is not in the tool card at
/// `panel` (screen area). Typing on the canvas is not such a field.
fn text_focus_outside(ctx: &egui::Context, panel: Option<egui::Rect>) -> bool {
    if !ctx.text_edit_focused() {
        return false;
    }
    let rect = ctx
        .memory(|m| m.focused())
        .and_then(|id| ctx.read_response(id))
        .map(|r| r.rect);
    !matches!((panel, rect), (Some(p), Some(r)) if p.contains_rect(r))
}

impl eframe::App for FlatCraftApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        #[cfg(target_os = "macos")]
        {
            let active = lock(&self.session).doc().id();
            let actions = self.menu.as_mut().map(|m| m.actions(active));
            if let Some(actions) = actions {
                let actions = self.menu_gate_with(actions, text_keys(ctx));
                self.apply(ctx, actions);
            }
        }
        guard_close(ctx, self);
        self.quit_when_stopped(ctx);
        self.quit_when_saved(ctx);
        self.pump_awake();
        self.pump_os_quit(ctx);
        // A job may have put another tool into its machine.
        lock(&self.session).follow_tools();
        // Also while the window is hidden.
        autosave::pump(self, ctx);
        // While the window is covered or minimized, eframe runs only this,
        // never `ui`: the USB poll goes on here, so a plotter that goes
        // away and comes back meanwhile is seen (#64). It asks for the
        // next pass itself (`request_repaint_after`). A shown frame runs
        // this and then `shell`, which pumps again: that second call finds
        // no listing due and no lock file to ask yet, so no work is done
        // twice.
        self.pump_devices(ctx);
        // Also while the window is minimised or hidden: a wait asks for
        // attention at its 10-minute mark (the repaint it asks for brings
        // this pass). `shell` pumps again in a shown frame; the title goes
        // out only when it changes and a wait asks only once.
        self.pump_attention(ctx);
    }

    /// A normal exit: every document was saved or thrown away, so this
    /// window's recovery folder goes.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Nothing is stored after this; its thread is not waited for.
        self.ui.prepare.handwriting.worker.stop();
        self.ui.settings.handwriting.close(&self.config_dir);
        // The system may end FlatCraft without a close request.
        self.save_typed_notes(&mut Vec::new());
        self.close_cut_list();
        self.autosave.exit();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        shell(ui, self);
    }
}

/// The material of the step being edited in `doc`: the one its test cut
/// card is about.
fn active_material(doc: &flatcraft_core::document::Document) -> String {
    doc.job
        .step(doc.active_step())
        .unwrap_or_else(|| doc.job.primary())
        .material_id
        .clone()
}

#[cfg(test)]
mod import_texts {
    use super::{DROP_HINT, sysclip, tools};

    /// Every text that lists what can be imported names all kinds of files.
    #[test]
    fn they_name_every_kind_of_file() {
        let files = tools::GROUPS.iter().find(|g| g.title == "Files").unwrap();
        let import = tools::TOOLS.iter().find(|t| t.id == "import").unwrap();
        let link = sysclip::kind_card(flatcraft_engine::paste::offer::Kind::Files);
        for text in [
            DROP_HINT,
            files.description,
            import.description,
            sysclip::FILE_LINK_CARD,
            link,
        ] {
            for kind in ["SVG", "PDF", "Illustrator", "DXF"] {
                assert!(text.contains(kind), "{kind}: {text}");
            }
        }
        // The hover cards explain the term.
        for card in [files.description, import.description, link] {
            assert!(card.contains("CAD"), "{card}");
        }
    }
}
