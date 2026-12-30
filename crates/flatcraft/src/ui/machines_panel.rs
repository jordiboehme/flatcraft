//! The Machines panel and its indicator in the app bar.
//!
//! The indicator sits before the Settings button in every workspace: the
//! machines icon alone while nothing is going on, else "<n> cutting"
//! ("drawing" for a pen, "running" for different tools) and
//! " · <m> waiting for you" (in `warn_text`). A click opens or folds the
//! panel, and it looks pressed while the panel is open. While something
//! waits, the click leads there instead, in every workspace
//! ([`WaitsFirst`]): to the job that waits the longest, picked in Jobs.
//!
//! The panel is docked (`machines_dock` in
//! [`super::frame::WorkspaceRow`]): left of the right panel (or its rail)
//! in Prepare and Layout, at the window's right edge on Home, under the
//! ribbon, [`metrics::MACHINES_PANEL_W`] wide when it opens; the canvas
//! makes room, so nothing covers Send. It is in the rails system
//! ([`super::rails`]): its chevron folds it to a rail with a state dot
//! and the indicator's words, it folds first below
//! [`super::rails::MACHINES_BELOW`], and the choice is kept in the
//! preferences. Escape does not fold it. One card per machine: a status
//! dot, the name, a tag for the kind and a meta line; each job in one
//! line, its name and its state word as in Jobs, with "Show in Jobs",
//! which switches there and picks it; after a file job, the button that
//! shows the file. Everything else about a job (its steps, its start
//! check, Pause, Stop and Cancel) is in Jobs, and so is what waits for
//! the person. The footer's "Show in Jobs (n)" goes there too. In Jobs
//! the panel does not dock, and the indicator is dimmed with why
//! ([`NO_DOCK`]). A plotter over USB says whether it is connected (by the
//! window's last poll, see [`super::devices`]), an untested model says
//! "Untested", and one that needs a reset says so under the connection
//! line and offers "I turned it off and on again"; one with an Eject mark
//! asks for Eject ("I pressed Eject") or whether the last job is done
//! ("It is done"). Never while its job is being sent: that job saves a
//! mark of its own, see [`shown_mark`].
//!
//! The jobs are read from the runner only when it changed
//! ([`JobRunner::revision`]); a job that ended makes the window read
//! `machines.toml` again, which the runner wrote (the last use, a
//! remembered folder). Every runner call is made after drawing, with the
//! session lock released, but for the reset's check inside the write
//! (`FlatCraftApp::clear_reset_mark`).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use egui::{RichText, Ui};
use flatcraft_core::document::Tool;
use flatcraft_device::Protocol;
use flatcraft_device::profile::ExportFile;
use flatcraft_engine::jobs::state::{CheckReason, JobState, JobView, StepState};
use flatcraft_engine::jobs::{JobId, JobPhase};
use flatcraft_engine::machines::{
    self, EjectReason, Machine, MachineId, MachineKind, MarkKind, SaveTo,
};

use super::dialog::{Answer, Dialog, Kind};
use super::groups::card;
use super::icons::Icon;
use super::metrics;
use super::settings::set_name;
use super::theme::Tokens;
use super::{Action, FlatCraftApp, IconLook, icon_toggle, lock};

// ---------------------------------------------------------------- texts

/// The panel's title, and the indicator's name while nothing is going on.
pub const TITLE: &str = "Machines";
/// The indicator's hover card.
pub const INDICATOR_HINT: &str = "Opens or folds the panel with your machines. When something waits for you, the click goes there instead.\nThe panel shows what each machine is doing. Find its job there and manage your machines. While jobs are going, this counts the ones that run right now.";
pub const MANAGE: &str = super::manage_machines::OPEN;
const MANAGE_HINT: &str = super::manage_machines::OPEN_HINT;
/// Why the indicator is dimmed in Jobs.
pub const NO_DOCK: &str = "Jobs has no Machines panel: every job and every machine that needs you is in the list on the right.";
/// Why the indicator is dimmed in another workspace without the panel.
pub const NO_DOCK_ELSEWHERE: &str =
    "The Machines panel shows in Home, Layout and Prepare. Go to Machines to see your machines.";
/// Why the indicator is dimmed in Machines.
pub const NO_DOCK_MACHINES: &str =
    "Machines shows every machine in the list on the left, so it has no Machines panel.";

/// Why the indicator is dimmed in the workspace `w`, `None` where the
/// panel docks.
pub fn no_dock(w: super::Workspace) -> Option<&'static str> {
    if super::frame::row(w).machines_dock {
        return None;
    }
    Some(match w {
        super::Workspace::Jobs => NO_DOCK,
        super::Workspace::Machines => NO_DOCK_MACHINES,
        _ => NO_DOCK_ELSEWHERE,
    })
}

/// The button of a job's line, and its card.
pub const SHOW_IN_JOBS: &str = super::toasts::SHOW_JOB;
pub const SHOW_IN_JOBS_HINT: &str = "Opens Jobs with this job picked: its steps, its start check and the buttons to pause or stop it.";
/// The card of the footer's button to Jobs.
pub const SHOW_ALL_HINT: &str = "Opens Jobs: every job going on now, the ones that wait their turn, and the latest ones that ended.";
pub const PAUSE: &str = "Pause";
/// The card of Pause.
pub const PAUSE_HINT: &str = "Pause stops sending. The plotter still finishes what it already has, and that can be the whole job.";
pub const RESUME: &str = "Resume";
pub(crate) const RESUME_HINT: &str = "Goes on with the paused job. On a machine with a knife, the start check comes first, since the mat may have been touched.";
pub const STOP: &str = "Stop";
pub(crate) const STOP_HINT: &str = "Ends this job here. FlatCraft asks first. The steps that did not run are dropped, and the job stays unfinished.";
/// The card of Stop on a job to a plotter over USB: what Stop reaches.
pub const STOP_USB_HINT: &str = "Stops the sending. The plotter finishes what it already holds: only its touchscreen or its power switch stops it.";
pub const CANCEL: &str = "Cancel";
pub(crate) const CANCEL_HINT: &str =
    "Takes this job out of the queue. Nothing of it was sent, so nothing is lost on the mat.";
/// The question of Stop.
pub const STOP_BODY: &str = "The job stays unfinished.";
pub const STOP_CONFIRM: &str = "Stop the job";
pub const KEEP_GOING: &str = "Keep going";
const STOP_CONFIRM_HINT: &str =
    "Stops the job at the next safe point. The steps that did not run are dropped.";
const KEEP_GOING_HINT: &str = "Closes this question. The job goes on as it was.";
const NO_JOB: &str = "Nothing to do. Send a job from Prepare.";
const SHOW_HINT: &str =
    "Opens the folder of the file this machine wrote last, with the file selected.";
const SHOWS_WHY: &str = super::jobs::MISSING;
/// The meta line of a job's machine that is no longer in the list.
pub const GONE: &str = "This machine is no longer in your list. Its job can still be stopped.";
const DOT_HINT: &str = "Magenta: a job is running. Amber: waiting for you. Green: ready. An empty ring: not connected.\nAmber also means a paused job, or a plotter that needs a reset or waits for Eject.";

/// The indicator's name and text for `c`: the title while nothing is
/// going on, else what runs and what waits.
pub fn indicator_label(c: &Counts) -> String {
    match (c.cutting, c.waiting) {
        (0, 0) => TITLE.to_string(),
        (_, 0) => running_part(c),
        (0, m) => waiting_part(m).trim_start_matches(" \u{b7} ").to_string(),
        (_, m) => format!("{}{}", running_part(c), waiting_part(m)),
    }
}

/// What a running step does, by its tool: the one place that picks the
/// word for the state of a job, its time left, the dots and the counts.
/// `None` (jobs with different tools, or a tool FlatCraft does not know):
/// the neutral word.
pub fn tool_word(tool: Option<Tool>) -> &'static str {
    match tool {
        Some(Tool::Blade) => "Cutting",
        Some(Tool::Pen) => "Drawing",
        None => "Running",
    }
}

/// The running part of the indicator: "1 cutting", "2 drawing", or "2
/// running" for jobs with different tools.
fn running_part(c: &Counts) -> String {
    format!("{} {}", c.cutting, tool_word(c.tool).to_lowercase())
}

/// The waiting part of the indicator: " · <m> waiting for you".
pub fn waiting_part(m: usize) -> String {
    format!(" \u{b7} {m} waiting for you")
}

/// The footer's button to Jobs, with how many jobs its list holds.
pub fn show_in_jobs(n: usize) -> String {
    format!("{SHOW_IN_JOBS} ({n})")
}

/// The line of a job: its name and its state word in Jobs.
pub fn job_line(name: &str, word: &str) -> String {
    format!("{name}: {word}")
}

/// The meta line of a plotter that is not connected, with when it was
/// used last ("2 days ago").
pub fn not_connected(last_used: Option<&str>) -> String {
    match last_used {
        Some(when) => format!("Not connected, last used {when}"),
        None => "Not connected, never used".to_string(),
    }
}

/// The meta line of a plotter that is connected, with when it was used
/// last.
pub fn connected(last_used: Option<&str>) -> String {
    match last_used {
        Some(when) => format!("Connected, last used {when}"),
        None => "Connected, never used".to_string(),
    }
}

/// `text` about step `step` of a job with `count` steps: "step 1 of 2 ·
/// <text>".
pub fn of_step(step: usize, count: usize, text: &str) -> String {
    format!("step {} of {count} \u{b7} {text}", step + 1)
}

pub(crate) fn percent(progress: f64) -> String {
    format!("{:.0}%", (progress.clamp(0.0, 1.0) * 100.0).floor())
}

/// The first word of the sent line of a job to a plotter over USB.
pub const SENT: &str = "Sent";
/// The sent line once the plotter has every byte of a job of one step.
pub const SENT_ALL: &str = "Sent: the plotter has the whole job";
/// The sent line once the plotter has every byte of a step of a job with
/// several (after "step 1 of 2 · ").
pub const SENT_STEP_ALL: &str = "Sent: the plotter has all of this step";
/// The line of a job paused on the plotter's touchscreen while FlatCraft
/// watches it cut.
pub const PAUSED_ON_PLOTTER: &str = "Paused on the plotter. Go on or cancel on its touchscreen.";
/// The card of the sent and time left lines.
pub const WATCH_CARD: &str = "Sent counts the bytes that went down the cable. Cutting or drawing is what the plotter does with them.\nIt has a buffer and goes on after the last byte, so FlatCraft keeps asking until it says it is done. The time left is a guess from the paths and the speed, like a GPS arrival time.";

/// The sent line of a job to a plotter over USB: "Sent 45%", or
/// [`SENT_ALL`] once every byte went out.
pub fn sent_line(progress: f64) -> String {
    if progress >= 1.0 {
        SENT_ALL.to_string()
    } else {
        format!("{SENT} {}", percent(progress))
    }
}

/// The sent line of step `step` of a job with `count` steps to a plotter
/// over USB: [`sent_line`] for one step, else "step 1 of 2 · Sent 45%" and
/// [`SENT_STEP_ALL`] once that step went out whole.
pub fn sent_of_step(step: usize, count: usize, progress: f64) -> String {
    match count {
        0 | 1 => sent_line(progress),
        _ if progress >= 1.0 => of_step(step, count, SENT_STEP_ALL),
        _ => of_step(step, count, &sent_line(progress)),
    }
}

/// The time left line of a job to a plotter over USB that works with
/// `tool`, with `seconds` left by the estimate; at 0 it should be done
/// soon.
pub fn time_left(tool: Option<Tool>, seconds: f64) -> String {
    let word = tool_word(tool);
    if seconds <= 0.0 {
        return format!("{word}, should be done soon");
    }
    if seconds < 60.0 {
        return format!("{word}, less than a minute left (estimate)");
    }
    let minutes = (seconds / 60.0).ceil() as u64;
    if minutes < 60 {
        format!("{word}, about {minutes} min left (estimate)")
    } else if minutes.is_multiple_of(60) {
        format!("{word}, about {} h left (estimate)", minutes / 60)
    } else {
        format!(
            "{word}, about {} h {} min left (estimate)",
            minutes / 60,
            minutes % 60
        )
    }
}

/// The title of Stop's question.
pub fn stop_title(job: &str) -> String {
    format!("Stop {job}?")
}

// ---------------------------------------------------------------- state

/// How many jobs cut right now and how many wait for the person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Running jobs ([`cuts`]).
    pub cutting: usize,
    /// The tool all of them work with; `None` for different tools (and
    /// while none runs).
    pub tool: Option<Tool>,
    /// Jobs at a start check, waiting for a folder, or paused, here or on
    /// the plotter's touchscreen ([`waits_for_you`]).
    pub waiting: usize,
}

/// True for a running job someone paused on the plotter's touchscreen: it
/// goes on only there.
pub(crate) fn paused_on_plotter(j: &JobView) -> bool {
    j.usb
        && matches!(
            j.state,
            JobState::Running {
                phase: JobPhase::PausedOnPlotter,
                ..
            }
        )
}

/// True for a job that goes on only when the person does something: a
/// start check, a folder to pick, a pause here or on the plotter. The one
/// rule of the indicator, the machine dots, the rails and the switcher's
/// marker; the state words of the rows follow it too.
pub(crate) fn waits_for_you(j: &JobView) -> bool {
    matches!(j.state, JobState::Waiting(_) | JobState::Paused { .. }) || paused_on_plotter(j)
}

/// True for a job that runs right now and waits for nobody.
pub(crate) fn cuts(j: &JobView) -> bool {
    matches!(j.state, JobState::Running { .. }) && !waits_for_you(j)
}

/// Where a click on the indicator leads while something waits for the
/// person. A job comes before a machine that needs a reset or waits for
/// Eject: Jobs shows those on top anyway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WaitsFirst {
    /// The job that waits the longest, and if something else waits too.
    Job { id: JobId, name: String, more: bool },
    /// No job waits, but this machine shows a mark.
    Machine { name: String },
}

/// What the indicator's hover card says while something waits: where the
/// click goes.
fn waits_card(w: &WaitsFirst) -> String {
    match w {
        WaitsFirst::Job {
            name, more: false, ..
        } => format!(
            "Opens Jobs with \"{}\" picked, the job that waits for you.\nIt can be a start check, a folder to pick, or a pause here or on the plotter.",
            super::groups::kept(name)
        ),
        WaitsFirst::Job {
            name, more: true, ..
        } => format!(
            "Opens Jobs with \"{}\" picked, the job that waits for you the longest.\nThe others are in the same list.",
            super::groups::kept(name)
        ),
        WaitsFirst::Machine { name } => format!(
            "Opens Jobs. No job waits, but {} needs you: its line at the top of the list says what to do.",
            super::groups::kept(name)
        ),
    }
}

/// A wait of a job: the job, and the step of a start check or a folder. A
/// job that goes on and waits again at its next step waits anew.
type Wait = (JobId, Option<usize>);

fn wait_of(j: &JobView) -> Wait {
    let step = match &j.state {
        JobState::Waiting(c) => Some(c.step_index),
        _ => None,
    };
    (j.id, step)
}

/// The job Stop asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopAsk {
    pub job: JobId,
    pub name: String,
    /// The job goes to a plotter over USB, which may go on for a moment.
    pub plotter: bool,
}

/// The Machines panel's state in the window.
#[derive(Default)]
pub struct MachinesPanel {
    /// Where the docked panel was drawn this frame; `None` while it is a
    /// rail.
    pub rect: Option<egui::Rect>,
    /// Where the rail was drawn this frame; `None` while the panel is
    /// open. On Home the notices stay left of it.
    pub rail: Option<egui::Rect>,
    /// The open Stop question.
    pub stop: Option<StopAsk>,
    /// What the person asked for in the panel this frame, done after the
    /// frame's drawing ([`FlatCraftApp::machines_panel`]).
    asked: Vec<Do>,
    /// The runner (its address) and revision of the last read.
    scanned: Option<(usize, u64)>,
    /// Every job of the runner, oldest first, as last read; shared with
    /// what a frame draws.
    jobs: Arc<Vec<JobView>>,
    /// The waits as last read, the longest first. Those of one read stand
    /// in the order of their jobs.
    waits: Vec<Wait>,
    /// The jobs that had ended at the last read.
    ended: HashSet<JobId>,
    /// Whether each file shown is still there, checked once per opening
    /// of the panel and again when a job ended, not every frame.
    exists: HashMap<PathBuf, bool>,
}

impl std::fmt::Debug for MachinesPanel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MachinesPanel")
            .field("rect", &self.rect)
            .field("stop", &self.stop)
            .field("jobs", &self.jobs.len())
            .finish_non_exhaustive()
    }
}

impl MachinesPanel {
    /// What the indicator counts, from every job: also one on a machine
    /// the panel hides (a test machine with the developer switch off).
    pub fn counts(&self) -> Counts {
        let mut c = Counts::default();
        for j in self.jobs.iter() {
            c.cutting += usize::from(cuts(j));
            c.waiting += usize::from(waits_for_you(j));
        }
        let mut tools = self
            .jobs
            .iter()
            .filter(|j| cuts(j))
            .map(|j| j.running_tool());
        let first = tools.next().flatten();
        c.tool = first.filter(|_| tools.all(|t| t == first));
        c
    }

    /// Every job of the runner, oldest first, as last read.
    pub(crate) fn jobs(&self) -> Arc<Vec<JobView>> {
        Arc::clone(&self.jobs)
    }

    /// Asks for `asked` as a click in the docked panel does: it is done
    /// after the frame ([`FlatCraftApp::machines_panel`]).
    pub(crate) fn ask(&mut self, asked: Vec<Do>) {
        self.asked.extend(asked);
    }
}

/// A plotter over USB without an active job that shows a mark
/// ([`FlatCraftApp::marked_idle`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marked {
    pub id: MachineId,
    pub name: String,
    pub mark: MarkKind,
    /// It needs a reset, and FlatCraft saw its plotter go away and come
    /// back ([`super::devices::BACK_AGAIN`]).
    pub back_again: bool,
}

/// What the person asked for in the panel this frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Do {
    /// "Show in Jobs" of this job.
    ShowJob(JobId),
    Reveal(PathBuf),
    Manage,
    /// The footer's "Show in Jobs (n)".
    ShowJobs,
    /// "I turned it off and on again" for this machine.
    Reset(MachineId),
    /// "I pressed Eject" or "It is done" for this machine.
    Eject(MachineId),
}

/// What a button of a job asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobVerb {
    Pause,
    Resume,
    /// Asks first.
    Stop,
    /// A job that ran a step already goes through Stop's question.
    Cancel,
    /// Opens the picker for a job that waits for a folder.
    PickFolder,
}

/// What a job's state looked like when its button was drawn: the state,
/// the reason of a wait, and whether a step ran.
#[derive(Debug, Clone, PartialEq)]
struct Seen(std::mem::Discriminant<JobState>, Option<CheckReason>, bool);

impl Seen {
    fn of(j: &JobView) -> Self {
        let reason = match &j.state {
            JobState::Waiting(c) => Some(c.reason.clone()),
            _ => None,
        };
        Self(std::mem::discriminant(&j.state), reason, ran(j))
    }
}

/// Whether job `j` ran a step already.
pub(crate) fn ran(j: &JobView) -> bool {
    j.steps.iter().any(|(_, s)| *s != StepState::Pending)
}

/// A click on a job's button, with the job as the button showed it: it
/// acts only while the job is still there ([`FlatCraftApp::act_on_job`]).
#[derive(Debug, Clone, PartialEq)]
pub struct JobAsk {
    pub verb: JobVerb,
    pub job: JobId,
    pub name: String,
    seen: Seen,
}

impl JobAsk {
    /// `verb` on the job `j` as it is shown now.
    pub fn new(verb: JobVerb, j: &JobView) -> Self {
        Self {
            verb,
            job: j.id,
            name: j.name.clone(),
            seen: Seen::of(j),
        }
    }
}

// ---------------------------------------------------------------- cards

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    /// A job runs, with this tool (`None`: not known here).
    Cutting(Option<Tool>),
    Waiting,
    Ready,
    NotConnected,
    /// A plotter over USB that waits for a switch off and on.
    NeedsReset,
}

/// How a plotter over USB is, by the last poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plug {
    Connected,
    NotConnected,
    /// Several plotters of its model and no saved serial.
    Several,
    /// Another FlatCraft window or an agent is sending to it: its reset
    /// mark is that job's own.
    SendingElsewhere,
}

/// Whether the window says that machine `m` needs a reset. A job that is
/// being sent (`sending`, [`super::devices::DevicePoll::sending`]) saves a
/// mark of its own before its first byte, so a crash leaves it set: that
/// mark is no reset to ask for while the job runs. A real mark cannot be
/// there with a running job, because a marked machine starts no job.
pub(crate) fn shows_reset(m: &Machine, sending: bool) -> bool {
    m.needs_reset && !sending
}

/// The mark the window shows for machine `m`: none while a job of `m` is
/// being sent here (`sending`) or by another FlatCraft process
/// (`elsewhere`), because the mark is then that job's own.
pub(crate) fn shown_mark(m: &Machine, sending: bool, elsewhere: bool) -> Option<MarkKind> {
    m.mark().filter(|_| !sending && !elsewhere)
}

/// The dot of a machine over USB with the plug `plug`, the shown mark
/// `mark` ([`shown_mark`]) and no job: a machine that needs a reset keeps
/// the reset dot, one with an Eject mark waits for the person (amber),
/// whatever the plug says.
pub(crate) fn idle_status(plug: Plug, mark: Option<MarkKind>) -> Status {
    match mark {
        _ if plug == Plug::SendingElsewhere => plug.status(),
        Some(MarkKind::PowerCycle) => Status::NeedsReset,
        Some(MarkKind::Eject(_)) => Status::Waiting,
        None => plug.status(),
    }
}

impl Plug {
    /// The plug of machine `m` (on `profile`) by the watch's last listing;
    /// `sending` while a job of `m` is being sent ([`shows_reset`]),
    /// `elsewhere` while another FlatCraft process sends one
    /// ([`super::devices::DevicePoll::elsewhere`]). No listing runs here.
    /// A reset mark does not hide the plotter: the card says both
    /// ([`shown_mark`] and [`idle_status`]).
    pub(crate) fn of(
        watch: &flatcraft_engine::devices::DeviceWatch,
        m: &Machine,
        profile: &flatcraft_device::PlotterProfile,
        sending: bool,
        elsewhere: bool,
    ) -> Self {
        use flatcraft_engine::devices::PlotterPick;
        // Any mark of a job another process sends is that job's own,
        // the Eject mark "end not seen" of its watch too.
        if m.has_mark() && elsewhere && !sending {
            return Plug::SendingElsewhere;
        }
        match watch.plotter_for(m, profile) {
            Ok(_) => Plug::Connected,
            Err(PlotterPick::SeveralConnected) => Plug::Several,
            Err(PlotterPick::NotConnected | PlotterPick::WrongSerial) => Plug::NotConnected,
        }
    }

    /// The dot of a machine with this plug and no job.
    pub(crate) fn status(self) -> Status {
        match self {
            Plug::Connected => Status::Ready,
            Plug::NotConnected | Plug::Several => Status::NotConnected,
            // It runs, from another window: nobody here knows its tool.
            Plug::SendingElsewhere => Status::Cutting(None),
        }
    }
}

/// One machine as its card shows it.
pub(crate) struct Card {
    pub(crate) id: MachineId,
    name: String,
    tag: String,
    meta: String,
    pub(crate) status: Status,
    /// The card of the meta line: what "Connected" or "Not connected"
    /// means and what to do.
    meta_card: Option<(&'static str, String)>,
    /// The mark the card shows, in its own line under the meta line. A
    /// [`MarkKind::PowerCycle`] offers "I turned it off and on again".
    mark: Option<MarkKind>,
    /// A plotter of a model nobody has cut with in FlatCraft yet: the
    /// card of its mark ([`super::devices::untested_card`]).
    untested: Option<&'static str>,
    /// It needs a reset ([`MarkKind::PowerCycle`]), and FlatCraft saw its
    /// plotter go away and come back: the card says so above the button
    /// ([`super::devices::BACK_AGAIN`]).
    back_again: bool,
    /// The active jobs, oldest first, each with the name its row in Jobs
    /// shows.
    jobs: Vec<(String, JobView)>,
    /// The file the machine's newest done job wrote, if that is its
    /// newest ended job.
    file: Option<PathBuf>,
}

/// The tag of a machine of `kind` on `profile`: "test machine", the
/// export's format, or the plotter's model.
fn tag(kind: MachineKind, profile: &flatcraft_device::PlotterProfile) -> String {
    match (kind, &profile.protocol) {
        (MachineKind::Test, _) => "test machine".to_string(),
        (_, Protocol::Export { format, .. }) => match format {
            ExportFile::Svg => "SVG".to_string(),
            ExportFile::Dxf => "DXF".to_string(),
        },
        _ if !profile.model.trim().is_empty() => profile.model.trim().to_string(),
        _ => profile.name.clone(),
    }
}

/// When `last_used` (RFC 3339) was, as "2 days ago", at `now`.
fn ago(last_used: &str, now: std::time::SystemTime) -> Option<String> {
    let then = last_used.parse::<jiff::Timestamp>().ok()?.as_second();
    let now = now.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
    let text = super::home::ago(now, u64::try_from(then).ok()?);
    (!text.is_empty()).then_some(text)
}

/// `active` with the name each job's row shows (every active job has
/// one): a design without a file goes by its tab.
fn named(app: &FlatCraftApp, active: Vec<JobView>) -> Vec<(String, JobView)> {
    active
        .into_iter()
        .map(|j| {
            let key = super::jobs::tree::RowKey::Job(j.id);
            let row = app.ui.jobs.rows.iter().find(|r| r.key == key);
            (row.map_or(&j.name, |r| &r.name).clone(), j)
        })
        .collect()
}

/// The card of machine `m`: `None` when its preset cannot be read, and for
/// the test machine while it is hidden.
fn listed_card(
    app: &FlatCraftApp,
    s: &flatcraft_engine::session::Session,
    watch: &flatcraft_engine::devices::DeviceWatch,
    m: &Machine,
    jobs: &[JobView],
) -> Option<Card> {
    let now = (app.wall_clock)();
    let profile = s.profiles.plotter(&m.profile_id).ok()?;
    let kind = machines::kind(&profile);
    let mine: Vec<&JobView> = jobs.iter().filter(|j| j.machine == m.id).collect();
    let active = active_of(&mine);
    // A hidden test machine shows while it has a job, so it can be
    // stopped.
    if kind == MachineKind::Test && !s.prefs.developer && active.is_empty() {
        return None;
    }
    let file = last_file(&mine);
    let sending = app.devices.sending.contains(&m.id);
    let elsewhere = app.devices.elsewhere.contains(&m.id);
    let plug = (kind == MachineKind::Usb).then(|| Plug::of(watch, m, &profile, sending, elsewhere));
    // A mark of a job that is being sent is that job's own: not shown.
    let mark = plug.and(shown_mark(m, sending, elsewhere));
    let reset = mark == Some(MarkKind::PowerCycle);
    let (meta, meta_card) = match plug {
        Some(plug) => usb_meta(m, plug, now, mark.is_some()),
        None => (meta(m, kind, &profile, &s.materials.data, now), None),
    };
    Some(Card {
        id: m.id.clone(),
        name: m.name.clone(),
        tag: tag(kind, &profile),
        meta,
        status: status_of(
            &active,
            plug.map_or(Status::Ready, |p| idle_status(p, mark)),
        ),
        meta_card,
        mark,
        untested: (kind == MachineKind::Usb && !profile.tested)
            .then(|| super::devices::untested_card(profile.is_send_only())),
        back_again: reset && watch.seen_away_and_back(m),
        jobs: named(app, active),
        file,
    })
}

/// The file the newest ended job of `mine` wrote, if it is done.
fn last_file(mine: &[&JobView]) -> Option<PathBuf> {
    mine.iter()
        .rev()
        .find(|j| !j.state.is_active())
        .filter(|j| j.state == JobState::Done)
        .and_then(|j| j.files.first().cloned())
}

/// What the machine `id` is doing, for Machines, with the jobs `jobs`. A
/// machine whose preset is missing has a card too: its mark can be
/// cleared and its jobs are found, and no plotter is looked for.
pub(crate) fn card_of(app: &FlatCraftApp, jobs: &[JobView], id: &MachineId) -> Option<Card> {
    let s = lock(&app.session);
    // Lock order: session, watch. Only the last listing is read here.
    let watch = flatcraft_engine::devices::lock(&s.devices);
    let m = s.machines.get(id)?;
    if s.profiles.plotter(&m.profile_id).is_ok() {
        return listed_card(app, &s, &watch, m, jobs);
    }
    let mine: Vec<&JobView> = jobs.iter().filter(|j| j.machine == m.id).collect();
    let active = active_of(&mine);
    let mark = shown_mark(
        m,
        app.devices.sending.contains(id),
        app.devices.elsewhere.contains(id),
    );
    Some(Card {
        id: m.id.clone(),
        name: m.name.clone(),
        tag: String::new(),
        meta: super::manage_machines::PRESET_GONE.to_string(),
        status: status_of(&active, idle_status(Plug::NotConnected, mark)),
        meta_card: None,
        mark,
        untested: None,
        back_again: mark == Some(MarkKind::PowerCycle) && watch.seen_away_and_back(m),
        jobs: named(app, active),
        file: last_file(&mine),
    })
}

/// The cards of the session's machines, with the jobs `jobs`.
fn cards(app: &FlatCraftApp, jobs: &[JobView]) -> Vec<Card> {
    let s = lock(&app.session);
    // Lock order: session, watch. Only the last listing is read here.
    let watch = flatcraft_engine::devices::lock(&s.devices);
    let mut out: Vec<Card> = s
        .machines
        .list
        .iter()
        .filter_map(|m| listed_card(app, &s, &watch, m, jobs))
        .collect();
    let seen: HashSet<MachineId> = out.iter().map(|c| c.id.clone()).collect();
    // A job whose machine left the list (or whose preset cannot be read)
    // keeps a plain card while it is not finished, so it can be stopped.
    let mut gone: Vec<&MachineId> = Vec::new();
    for j in jobs.iter().filter(|j| j.state.is_active()) {
        if !seen.contains(&j.machine) && !gone.contains(&&j.machine) {
            gone.push(&j.machine);
        }
    }
    for id in gone {
        let mine: Vec<&JobView> = jobs.iter().filter(|j| &j.machine == id).collect();
        let active = active_of(&mine);
        out.push(Card {
            id: id.clone(),
            name: active[0].machine_name.clone(),
            tag: String::new(),
            meta: GONE.to_string(),
            status: status_of(&active, Status::Ready),
            meta_card: None,
            mark: None,
            untested: None,
            back_again: false,
            jobs: named(app, active),
            file: None,
        });
    }
    out
}

/// The jobs of `mine` that are not finished, oldest first.
fn active_of(mine: &[&JobView]) -> Vec<JobView> {
    mine.iter()
        .filter(|j| j.state.is_active())
        .map(|j| (*j).clone())
        .collect()
}

/// The status of a machine with the jobs `active`; `idle` while it has no
/// job that runs or waits (a plotter over USB: by its [`Plug`]).
pub(crate) fn status_of(active: &[JobView], idle: Status) -> Status {
    if let Some(j) = active.iter().find(|j| cuts(j)) {
        Status::Cutting(j.running_tool())
    } else if active.iter().any(waits_for_you) {
        Status::Waiting
    } else {
        idle
    }
}

/// The meta line of a plotter over USB with the plug `plug`, and the card
/// of the line: whether it is connected (and when it was used last), that
/// another FlatCraft sends to it, or that several of its model are
/// connected. A mark has a line of its own ([`Card::mark`]); `marked`
/// says one is shown, so the card of "Connected" does not promise that a
/// job goes down the cable now.
fn usb_meta(
    m: &Machine,
    plug: Plug,
    now: std::time::SystemTime,
    marked: bool,
) -> (String, Option<(&'static str, String)>) {
    use flatcraft_engine::jobs::usb::{SENDING_ELSEWHERE, SEVERAL};
    let last = m.remembered.last_used.as_deref().and_then(|w| ago(w, now));
    match plug {
        Plug::SendingElsewhere => (
            SENDING_ELSEWHERE.to_string(),
            Some((
                "Sending elsewhere",
                super::devices::SENDING_ELSEWHERE_CARD.to_string(),
            )),
        ),
        Plug::Several => (
            SEVERAL.to_string(),
            Some(("Which plotter?", super::devices::SEVERAL_CARD.to_string())),
        ),
        Plug::Connected => (
            connected(last.as_deref()),
            Some((
                "Connected",
                if marked {
                    super::devices::CONNECTED_MARKED_CARD
                } else {
                    super::devices::CONNECTED_CARD
                }
                .to_string(),
            )),
        ),
        Plug::NotConnected => (
            not_connected(last.as_deref()),
            Some(("Not connected", super::devices::not_connected_here())),
        ),
    }
}

/// The meta line of machine `m` that is not a plotter over USB
/// ([`usb_meta`]): where a file machine saves, what the test machine cut
/// last.
fn meta(
    m: &Machine,
    kind: MachineKind,
    profile: &flatcraft_device::PlotterProfile,
    materials: &flatcraft_materials::Materials,
    now: std::time::SystemTime,
) -> String {
    match kind {
        MachineKind::Usb => usb_meta(m, Plug::NotConnected, now, false).0,
        MachineKind::File | MachineKind::Export => match &m.saving() {
            SaveTo::Ask => "Asks where to save each file".to_string(),
            SaveTo::Remember(None) => "Asks where to save at the first send".to_string(),
            SaveTo::Remember(Some(p)) => format!("Saves to {}", p.display()),
        },
        MachineKind::Test => {
            let material = m.remembered.material_id.as_deref().map(|id| {
                materials
                    .material_ref(id)
                    .map_or_else(|| id.to_string(), |x| x.display_name())
            });
            let mat = m.remembered.mat_id.as_deref().map(|id| {
                profile
                    .media
                    .iter()
                    .find(|x| x.id == id)
                    .map_or_else(|| id.to_string(), |x| x.name.clone())
            });
            match (material, mat) {
                (Some(a), Some(b)) => format!("Last: {a} on {b}"),
                (Some(a), None) => format!("Last: {a}"),
                _ => "Pretends to cut and writes nothing".to_string(),
            }
        }
    }
}

// ---------------------------------------------------------------- drawing

/// The status dot: filled for running, waiting and ready, an empty ring
/// for a plotter that is not connected.
pub(crate) fn dot(ui: &mut Ui, t: &Tokens, status: Status) {
    // Drawing geometry: the dot inside its marker slot.
    const RADIUS: f32 = 4.0;
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(
            metrics::MARKER_W,
            metrics::line_height(ui, &metrics::body()),
        ),
        egui::Sense::hover(),
    );
    let c = rect.center();
    let fill = match status {
        Status::Cutting(_) => Some(t.accent_cut),
        Status::Waiting | Status::NeedsReset => Some(t.warn),
        Status::Ready => Some(t.ok),
        Status::NotConnected => None,
    };
    match fill {
        Some(color) => {
            ui.painter().circle_filled(c, RADIUS, color);
        }
        None => {
            ui.painter()
                .circle_stroke(c, RADIUS - 0.5, egui::Stroke::new(1.0, t.text_dim));
        }
    }
    let name = match status {
        Status::Cutting(tool) => tool_word(tool),
        Status::Waiting => "Waiting for you",
        Status::Ready => "Ready",
        Status::NotConnected => "Not connected",
        Status::NeedsReset => "Needs a reset",
    };
    card(&r, name, DOT_HINT, None, false);
}

/// A small text button with its hover card and an optional reason that
/// dims it.
fn button(ui: &mut Ui, label: &str, hint: &str, why: Option<&str>) -> bool {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    card(&r, label, hint, why, false);
    r.clicked()
}

/// One job of a machine in one line: its name and state word (amber
/// while it waits for the person), cut short when they do not fit, and
/// "Show in Jobs" at the right end.
fn job_line_ui(ui: &mut Ui, t: &Tokens, name: &str, j: &JobView, out: &mut Vec<Do>) {
    let (word, waits) = super::jobs::panel::live_word(j);
    let line = job_line(name, &word);
    let ink = if waits { t.warn_text } else { t.text };
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), metrics::CONTROL),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            if button(ui, SHOW_IN_JOBS, SHOW_IN_JOBS_HINT, None) {
                out.push(Do::ShowJob(j.id));
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let r = ui.add(
                    egui::Label::new(RichText::new(&line).color(ink))
                        .truncate()
                        .sense(egui::Sense::hover()),
                );
                // The whole line, also when it is cut short, and where a
                // job paused on the plotter goes on.
                if paused_on_plotter(j) {
                    let text = super::groups::with_note("", &format!("{PAUSED_ON_PLOTTER}\n"))
                        + SHOW_IN_JOBS_HINT;
                    card(&r, &line, &super::groups::kept(&text), None, false);
                } else {
                    card(&r, &line, SHOW_IN_JOBS_HINT, None, false);
                }
            });
        },
    );
}

/// The "Untested" caption of a plotter model nobody has cut with in
/// FlatCraft yet, with its card `text` ([`super::devices::untested_card`]).
pub(crate) fn untested(ui: &mut Ui, t: &Tokens, text: &str) {
    let r = ui.add(
        egui::Label::new(
            RichText::new(super::devices::UNTESTED)
                .font(metrics::caption())
                .color(t.warn_text),
        )
        .sense(egui::Sense::hover()),
    );
    card(&r, super::devices::UNTESTED, text, None, false);
}

/// What the button under a mark asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MarkAsk {
    /// "I turned it off and on again" for this machine.
    Reset(MachineId),
    /// "I pressed Eject" or "It is done" for this machine.
    Eject(MachineId),
}

/// The line of machine `id`'s mark and its button: a switch off and on
/// ([`MarkKind::PowerCycle`], with what FlatCraft saw of the plotter:
/// `back_again`), an end nobody saw ("It is done"), or Eject after a
/// cancel or a stop. Returns what the button asked for. The Machines
/// panel's cards and the machine rows of Jobs share it.
pub(crate) fn mark_lines(
    ui: &mut Ui,
    t: &Tokens,
    id: &MachineId,
    mark: Option<MarkKind>,
    back_again: bool,
) -> Option<MarkAsk> {
    use super::devices as d;
    let (line, title, label, hint, act) = match mark {
        None => return None,
        Some(MarkKind::PowerCycle) => (
            flatcraft_engine::jobs::usb::NEEDS_RESET,
            "Needs a reset",
            d::RESET_BUTTON,
            d::RESET_HINT,
            MarkAsk::Reset(id.clone()),
        ),
        Some(MarkKind::Eject(EjectReason::EndNotSeen)) => (
            d::END_NOT_SEEN_TEXT,
            "Is it done?",
            d::END_SEEN_BUTTON,
            d::END_SEEN_HINT,
            MarkAsk::Eject(id.clone()),
        ),
        Some(MarkKind::Eject(_)) => (
            d::EJECT_TEXT,
            "Eject first",
            d::EJECT_BUTTON,
            d::EJECT_HINT,
            MarkAsk::Eject(id.clone()),
        ),
    };
    // The line's card says what the button below it does.
    let r = ui.add(
        egui::Label::new(RichText::new(line).color(t.warn_text))
            .wrap()
            .sense(egui::Sense::hover()),
    );
    card(&r, title, hint, None, false);
    if back_again {
        ui.add(egui::Label::new(RichText::new(d::BACK_AGAIN).color(t.text_dim)).wrap());
    }
    button(ui, label, hint, None).then_some(act)
}

/// The lines under a machine's name: the connection, its mark with the
/// button, its jobs and the button to its last file.
pub(crate) fn state_lines(
    ui: &mut Ui,
    t: &Tokens,
    exists: &mut HashMap<PathBuf, bool>,
    c: &Card,
    out: &mut Vec<Do>,
) {
    let meta = ui.add(
        egui::Label::new(RichText::new(&c.meta).color(t.text_dim))
            .wrap()
            .sense(egui::Sense::hover()),
    );
    if let Some((title, text)) = &c.meta_card {
        card(&meta, title, text, None, false);
    }
    match mark_lines(ui, t, &c.id, c.mark, c.back_again) {
        Some(MarkAsk::Reset(id)) => out.push(Do::Reset(id)),
        Some(MarkAsk::Eject(id)) => out.push(Do::Eject(id)),
        None => {}
    }
    for (name, j) in &c.jobs {
        job_line_ui(ui, t, name, j, out);
    }
    if let Some(file) = &c.file {
        let there = *exists.entry(file.clone()).or_insert_with(|| file.exists());
        let why = (!there).then_some(SHOWS_WHY);
        if button(ui, super::files::show_in_label(), SHOW_HINT, why) {
            out.push(Do::Reveal(file.clone()));
        }
    }
}

/// One machine's card.
fn machine_card(
    ui: &mut Ui,
    t: &Tokens,
    exists: &mut HashMap<PathBuf, bool>,
    c: &Card,
    out: &mut Vec<Do>,
) {
    let dim = c.status == Status::NotConnected;
    let ink = if dim { t.text_dim } else { t.text };
    egui::Frame::new()
        .fill(t.surface)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.radius)
        .inner_margin(egui::Margin::same(metrics::CARD_PAD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
            ui.horizontal(|ui| {
                dot(ui, t, c.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(&c.tag)
                            .font(metrics::caption())
                            .color(t.text_dim),
                    );
                    if let Some(text) = c.untested {
                        untested(ui, t, text);
                    }
                    // The name takes what is left; cut short, it has a tooltip.
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let name = RichText::new(&c.name)
                            .font(metrics::section_title())
                            .color(ink);
                        ui.add(egui::Label::new(name).truncate());
                    });
                });
            });
            state_lines(ui, t, exists, c, out);
            if c.jobs.is_empty() && !dim && c.mark.is_none() {
                ui.label(RichText::new(NO_JOB).color(t.text_dim));
            }
        });
}

/// The content of the open panel: its header with the fold button, the
/// machine cards in a scroll area and the footer row. Never call it while
/// holding the session lock.
pub(crate) fn content(ui: &mut Ui, app: &mut FlatCraftApp) {
    let t = app.tokens;
    // "Show in Jobs (n)" counts the rows as they are now, also in the frame
    // the panel opened.
    app.pump_jobs();
    let jobs = app.ui.machines.jobs();
    let cards = cards(app, &jobs);
    let count = app.ui.jobs.count();
    let mut out = Vec::new();
    let panel = &mut app.ui.machines;
    let fold = super::rails::header(
        ui,
        super::rails::SidePanel::Machines,
        super::rails::Side::Right,
        TITLE,
    );
    ui.add_space(metrics::SPACE_8);
    // The footer row in its own rect at the foot of the panel's room, so
    // it never reaches past the bottom padding; the cards scroll above it.
    let room = ui.max_rect();
    let foot = egui::Rect::from_x_y_ranges(
        room.x_range(),
        (room.bottom() - metrics::ROW)..=room.bottom(),
    );
    let body = (foot.top() - metrics::SPACE_8 - ui.cursor().top()).max(0.0);
    egui::ScrollArea::vertical()
        .max_height(body)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_8;
            for c in &cards {
                ui.push_id(&c.id.0, |ui| {
                    machine_card(ui, &t, &mut panel.exists, c, &mut out)
                });
            }
        });
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("flatcraft-machines-footer")
            .max_rect(foot)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if button(&mut footer, &show_in_jobs(count), SHOW_ALL_HINT, None) {
        out.push(Do::ShowJobs);
    }
    if button(&mut footer, MANAGE, MANAGE_HINT, None) {
        out.push(Do::Manage);
    }
    ui.advance_cursor_after_rect(foot);
    panel.asked.extend(out);
    if fold {
        app.set_machines_open(false);
    }
}

/// After the panel or its rail is drawn: where it is, for the toasts and
/// the app bar. While it is a rail the next opening looks at the files
/// again.
pub(crate) fn shown(app: &mut FlatCraftApp, shown: super::panel::Shown) {
    let panel = &mut app.ui.machines;
    panel.rect = shown.panel;
    panel.rail = shown.rail;
    if shown.panel.is_none() {
        panel.exists.clear();
    }
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Whether the Machines panel shows docked (not folded to its rail).
    pub fn machines_open(&self) -> bool {
        !self
            .ui
            .prepare
            .panels
            .collapsed(super::rails::SidePanel::Machines)
    }

    /// Opens or folds the Machines panel, as the person's own choice.
    pub fn set_machines_open(&mut self, open: bool) {
        self.ui
            .prepare
            .panels
            .set_collapsed(super::rails::SidePanel::Machines, !open);
    }

    /// What the indicator counts: the jobs ([`MachinesPanel::counts`]),
    /// and as waiting for the person every plotter over USB without an
    /// active job that shows a mark (a reset, Eject, or "Is it done?"),
    /// as its amber dot does ([`idle_status`]): [`Self::marked_idle`].
    pub fn indicator_counts(&self) -> Counts {
        let mut c = self.ui.machines.counts();
        c.waiting += self.marked_idle().len();
        c
    }

    /// Where a click on the indicator leads; `None` while nothing waits.
    pub(crate) fn waits_first(&self) -> Option<WaitsFirst> {
        let p = &self.ui.machines;
        let marked = self.marked_idle();
        let first = p.waits.first().map(|(id, _)| *id);
        match p.jobs.iter().find(|j| Some(j.id) == first) {
            Some(j) => Some(WaitsFirst::Job {
                id: j.id,
                name: j.name.clone(),
                more: p.waits.len() + marked.len() > 1,
            }),
            None => marked
                .into_iter()
                .next()
                .map(|m| WaitsFirst::Machine { name: m.name }),
        }
    }

    /// The click on the indicator while something waits: what "Show in
    /// Jobs" does for that job.
    pub(crate) fn show_waiting(&mut self) {
        match self.waits_first() {
            Some(WaitsFirst::Job { id, .. }) => self.show_job(id),
            _ => self.show_jobs(),
        }
    }

    /// The plotters over USB without an active job that show a mark, in
    /// the list's order: what the indicator counts besides the jobs, and
    /// the machine rows at the top of Now in Jobs. One rule for both, so
    /// they never disagree.
    pub(crate) fn marked_idle(&self) -> Vec<Marked> {
        let p = &self.ui.machines;
        let s = lock(&self.session);
        let mut out = Vec::new();
        for m in &s.machines.list {
            let sending = self.devices.sending.contains(&m.id);
            let elsewhere = self.devices.elsewhere.contains(&m.id);
            let Some(mark) = shown_mark(m, sending, elsewhere) else {
                continue;
            };
            if p.jobs
                .iter()
                .any(|j| j.machine == m.id && j.state.is_active())
            {
                continue;
            }
            let usb = s
                .profiles
                .plotter(&m.profile_id)
                .is_ok_and(|pr| machines::kind(&pr) == MachineKind::Usb);
            if usb {
                out.push(Marked {
                    id: m.id.clone(),
                    name: m.name.clone(),
                    mark,
                    back_again: false,
                });
            }
        }
        // Lock order: session, watch.
        if out.iter().any(|m| m.mark == MarkKind::PowerCycle) {
            let watch = flatcraft_engine::devices::lock(&s.devices);
            for m in &mut out {
                m.back_again = m.mark == MarkKind::PowerCycle
                    && s.machines
                        .get(&m.id)
                        .is_some_and(|machine| watch.seen_away_and_back(machine));
            }
        }
        out
    }

    /// Reads the runner's jobs when they changed, for the indicator and
    /// the panel. A job that ended makes the window read `machines.toml`
    /// again: the runner wrote the machine's last use there (and a
    /// remembered folder). Never call it while holding the session lock.
    pub(crate) fn pump_machines(&mut self) {
        let runner = Arc::clone(&lock(&self.session).jobs);
        let key = (Arc::as_ptr(&runner) as usize, runner.revision());
        let p = &mut self.ui.machines;
        if p.scanned == Some(key) {
            return;
        }
        p.scanned = Some(key);
        p.jobs = Arc::new(runner.jobs());
        let now: Vec<Wait> = p
            .jobs
            .iter()
            .filter(|j| waits_for_you(j))
            .map(wait_of)
            .collect();
        p.waits.retain(|w| now.contains(w));
        for w in now {
            if !p.waits.contains(&w) {
                p.waits.push(w);
            }
        }
        let ended: HashSet<JobId> = p
            .jobs
            .iter()
            .filter(|j| !j.state.is_active())
            .map(|j| j.id)
            .collect();
        let newly = ended.iter().any(|id| !p.ended.contains(id));
        p.ended = ended;
        // The Stop question goes with its job.
        if let Some(ask) = &p.stop
            && !p
                .jobs
                .iter()
                .any(|j| j.id == ask.job && j.state.is_active())
        {
            p.stop = None;
        }
        if newly {
            // A job may have written a file that was missing before.
            self.ui.machines.exists.clear();
            self.ui.manage.exists.clear();
            self.reload_machines();
        }
    }

    /// Does what the person asked for in the docked panel this frame
    /// ([`super::frame::show`] drew it), with the session lock released.
    pub(crate) fn machines_panel(&mut self, ctx: &egui::Context) {
        let asked = std::mem::take(&mut self.ui.machines.asked);
        if asked.is_empty() {
            return;
        }
        for a in asked {
            match a {
                Do::ShowJob(id) => self.show_job(id),
                Do::Reveal(file) => self.apply(ctx, vec![Action::Reveal(file)]),
                Do::Manage => self.show_machines(),
                Do::ShowJobs => self.show_jobs(),
                Do::Reset(id) => self.clear_reset_mark(&id),
                Do::Eject(id) => self.clear_eject_mark(&id),
            }
        }
        ctx.request_repaint();
    }

    /// Does what a job's button in Jobs asked for (its row's or the
    /// bar's). The job is read again first (the session lock only to
    /// reach the runner): when it moved on since the button was drawn,
    /// nothing happens and the next frame shows its new buttons. Stop
    /// asks first, and so does Cancel of a job that ran a step; a
    /// question never opens over another dialog. Resume shows the job's
    /// check in Jobs ([`FlatCraftApp::show_job`]). Cancel forgets a
    /// watched send only when the job really ended Cancelled.
    pub fn act_on_job(&mut self, ask: JobAsk) {
        let runner = Arc::clone(&lock(&self.session).jobs);
        let Some(now) = runner.get(ask.job) else {
            return;
        };
        if !now.state.is_active() || Seen::of(&now) != ask.seen {
            return;
        }
        let id = ask.job;
        let plotter = {
            let s = lock(&self.session);
            s.machines
                .get(&now.machine)
                .and_then(|m| s.profiles.plotter(&m.profile_id).ok())
                .is_some_and(|p| machines::kind(&p) == MachineKind::Usb)
        };
        // The name the job's row shows: a design without a file is named
        // after its tab.
        let name = self.shown_job_name(runner.frozen(id).as_deref(), &now.name);
        let ask_stop = |app: &mut Self| {
            if !super::modal_open(app) {
                app.ui.machines.stop = Some(StopAsk {
                    job: id,
                    name: name.clone(),
                    plotter,
                });
            }
        };
        match ask.verb {
            JobVerb::Pause => runner.pause(id),
            JobVerb::Resume => {
                if let Err(e) = runner.resume(id) {
                    self.toast(super::toasts::Toast::error(super::person_text(&e)));
                    return;
                }
                // The person's own click: a Resume check shows in Jobs,
                // unfolded. A job that goes on without one (a file job)
                // leaves the person where they are.
                let checks = runner.get(id).is_some_and(|j| {
                    matches!(&j.state, JobState::Waiting(c) if super::start_check::is_start_check(c))
                });
                if checks {
                    self.show_job(id);
                }
            }
            JobVerb::Stop => ask_stop(self),
            // A job that already ran a step is stopped, not cancelled:
            // that goes through Stop's question.
            JobVerb::Cancel if ran(&now) => ask_stop(self),
            JobVerb::Cancel => {
                runner.cancel(id);
                if runner
                    .get(id)
                    .is_some_and(|v| v.state == JobState::Cancelled)
                {
                    self.sends.forget(id);
                }
            }
            JobVerb::PickFolder => self.sends.ask_first(id),
        }
    }

    /// Shows Stop's question while it is open, and stops the job when the
    /// person confirms. Not while the outcome question is open: one dialog
    /// at a time. Enter and Escape keep going.
    pub(crate) fn stop_question(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.ui.machines.stop.clone() else {
            return;
        };
        if self.ui.outcome.is_some() {
            return;
        }
        let t = self.tokens;
        // Enter and Escape keep going: only a click stops the job.
        let mut dialog = Dialog::new("flatcraft-stop-job", Kind::Warning, stop_title(&ask.name))
            .about(ask.job.0)
            .safe_default()
            .body(STOP_BODY);
        if ask.plotter {
            dialog = dialog.body(super::devices::STOP_PLOTTER);
        }
        let answer = dialog
            .primary(STOP_CONFIRM)
            .primary_hint(STOP_CONFIRM_HINT)
            .cancel(KEEP_GOING)
            .cancel_hint(KEEP_GOING_HINT)
            .show(ctx, &t, |_| {});
        let Some(answer) = answer else { return };
        self.ui.machines.stop = None;
        if answer == Answer::Primary {
            let runner = Arc::clone(&lock(&self.session).jobs);
            runner.stop(ask.job);
        }
        ctx.request_repaint();
    }
}

/// The indicator in the app bar: the machines icon while nothing is
/// going on, else what runs and what waits. It looks pressed while the
/// panel is `open`. Dimmed with `why` where the panel does not dock
/// ([`no_dock`]); it still shows its counts. While something waits it is a
/// plain button to it (`waits`) in every workspace, never pressed or
/// dimmed. Returns its response.
pub(crate) fn indicator(
    ui: &mut Ui,
    t: &Tokens,
    counts: Counts,
    open: bool,
    why: Option<&str>,
    waits: Option<&WaitsFirst>,
) -> egui::Response {
    let (open, why) = match waits {
        Some(_) => (false, None),
        None => (open, why),
    };
    let label = indicator_label(&counts);
    if counts == Counts::default() {
        return icon_toggle(
            ui,
            Icon::Machines,
            IconLook::Flat,
            TITLE,
            INDICATOR_HINT,
            open,
            why,
        );
    }
    let tex = super::icons::texture(ui.ctx(), Icon::Machines, super::ICON_SIZE);
    let image = egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(super::ICON_SIZE),
    ));
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    let format = |color| egui::TextFormat::simple(font.clone(), color);
    match (counts.cutting, counts.waiting) {
        (0, m) => job.append(
            &indicator_label(&Counts {
                waiting: m,
                ..Counts::default()
            }),
            0.0,
            format(t.warn_text),
        ),
        (_, 0) => job.append(&running_part(&counts), 0.0, format(t.text)),
        (_, m) => {
            job.append(&running_part(&counts), 0.0, format(t.text));
            job.append(&waiting_part(m), 0.0, format(t.warn_text));
        }
    }
    // Flat until the pointer is on it, framed while the panel is open.
    let r = ui.add_enabled(
        why.is_none(),
        egui::Button::image_and_text(image, job)
            .frame_when_inactive(open)
            .selected(open),
    );
    if let Some(w) = waits {
        set_name(ui, &r, &label);
        card(&r, SHOW_IN_JOBS, &waits_card(w), None, false);
        return r;
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, why.is_none(), open, &label));
    set_name(ui, &r, &label);
    card(&r, TITLE, INDICATOR_HINT, why, false);
    r
}

#[cfg(test)]
mod tests {
    use super::{Plug, Status, ago, connected, idle_status};
    use flatcraft_engine::machines::{EjectReason, MarkKind};

    #[test]
    fn last_used_reads_in_lower_case() {
        let now_s = 1_800_000_000_i64;
        let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(now_s as u64);
        let at = |back: i64| {
            jiff::Timestamp::from_second(now_s - back)
                .unwrap()
                .to_string()
        };
        assert_eq!(
            connected(ago(&at(10), now).as_deref()),
            "Connected, last used just now"
        );
        assert_eq!(
            connected(ago(&at(90_000), now).as_deref()),
            "Connected, last used yesterday"
        );
    }

    #[test]
    fn an_eject_mark_waits_for_the_person() {
        for reason in [
            EjectReason::EndNotSeen,
            EjectReason::CancelledAtPlotter,
            EjectReason::StoppedBeforeHome,
        ] {
            let mark = Some(MarkKind::Eject(reason));
            assert_eq!(idle_status(Plug::Connected, mark), Status::Waiting);
            assert_eq!(idle_status(Plug::NotConnected, mark), Status::Waiting);
            assert_eq!(
                idle_status(Plug::SendingElsewhere, mark),
                Status::Cutting(None)
            );
        }
        let reset = Some(MarkKind::PowerCycle);
        assert_eq!(idle_status(Plug::Connected, reset), Status::NeedsReset);
        assert_eq!(idle_status(Plug::Connected, None), Status::Ready);
    }
}
