//! The Machines panel and its indicator in the app bar.
//!
//! The indicator sits before the Settings button in every workspace: the
//! machines icon alone while nothing is going on, else "<n> cutting" and
//! " · <m> waiting for you" (in `warn_text`). A click opens or folds the
//! panel, and it looks pressed while the panel is open.
//!
//! The panel is docked (`machines_dock` in [`super::frame::WorkspaceRow`]):
//! left of the right panel (or its rail) in Prepare and Layout, at the
//! window's right edge on Home, under the ribbon, [`metrics::MACHINES_PANEL_W`] wide when it opens; the canvas
//! makes room, so nothing covers Send. It is in the rails system
//! ([`super::rails`]): its chevron folds it to a rail with a state dot and
//! the indicator's words, it folds first below
//! [`super::rails::MACHINES_BELOW`], and the choice is kept in the
//! preferences. Escape does not fold it. One card per machine: a
//! status dot, the name, a tag for the kind and a meta line; the current
//! job with its progress, its steps and Pause, Resume or Stop; the queue
//! with Cancel; after a file job, the button that shows the file. A job
//! that waits for the person offers the way back to its question: the
//! start check, or the folder picker. Stop asks first. A plotter over USB
//! says whether it is connected (by the window's last poll, see
//! [`super::devices`]), an untested model says "Untested", and one that
//! needs a reset says so under the connection line and offers "I turned it
//! off and on again"; one with an Eject mark asks for Eject ("I pressed
//! Eject") or whether the last job is done ("It is done"). Never while its
//! job is being sent: that job saves a mark of its own, see
//! [`shown_mark`]. A job to a plotter over USB shows what was sent and
//! what the plotter cuts apart ([`sent_line`], [`cut_left`]).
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
use flatcraft_device::Protocol;
use flatcraft_device::profile::ExportFile;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{CheckReason, JobPhase, JobState, JobView, StepState};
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
pub const INDICATOR_HINT: &str = "See what each machine is doing, pause or stop a job and manage your machines. While jobs are going, it counts the machines that cut right now and the jobs that wait for you (a start check, a folder to pick, a pause). Click to open or fold the panel.";
pub const MANAGE: &str = super::manage_machines::OPEN;
const MANAGE_HINT: &str = super::manage_machines::OPEN_HINT;
const ALL_JOBS_HINT: &str = "Opens the jobs list: the jobs going on now and the latest ones that ended, with their files and ratings. Every job is in the journal there.";
pub const PAUSE: &str = "Pause";
/// The card of Pause.
pub const PAUSE_HINT: &str = "Pause stops sending. The plotter still cuts what it already has, and that can be the whole job.";
pub const RESUME: &str = "Resume";
pub(crate) const RESUME_HINT: &str = "Goes on with the paused job. On a machine with a knife, the start check comes first, since the mat may have been touched.";
pub const STOP: &str = "Stop";
pub(crate) const STOP_HINT: &str = "Ends this job here. FlatCraft asks first. The steps that did not run are dropped, and the cut stays unfinished.";
/// The card of Stop on a job to a plotter over USB: what Stop reaches.
pub const STOP_USB_HINT: &str = "Stop ends the sending. What the plotter already holds is cut unless you cancel on its touchscreen. Only the touchscreen or the power switch stops the knife.";
pub const CANCEL: &str = "Cancel";
pub(crate) const CANCEL_HINT: &str =
    "Takes this job out of the queue. Nothing of it was sent, so nothing is lost on the mat.";
pub const CONTINUE: &str = "Continue...";
const CONTINUE_HINT: &str = "Opens the check before the next step: what to change on the machine, and the button that starts the step.";
/// The question of Stop.
pub const STOP_BODY: &str = "The cut stays unfinished.";
pub const STOP_CONFIRM: &str = "Stop the job";
pub const KEEP_GOING: &str = "Keep going";
const STOP_CONFIRM_HINT: &str =
    "Stops the job at the next safe point. The steps that did not run are dropped.";
const KEEP_GOING_HINT: &str = "Closes this question. The job goes on as it was.";
/// A job that waits at its start check.
pub const WAITING_CHECK: &str = "Waiting for you: the start check";
/// A job that waits between its steps.
pub const WAITING_STEP: &str = "Waiting for you: the next step";
/// A job that waits for a folder.
pub const WAITING_FOLDER: &str = flatcraft_engine::jobs::state::WAITING_FOR_FOLDER;
pub(crate) const PREPARING: &str = "Getting ready...";
pub(crate) const QUEUED: &str = "Next in line";
/// The heading of a machine's queue.
pub const QUEUE: &str = "Up next";
const NO_JOB: &str = "Nothing to do. Send a job from Prepare.";
const SHOW_HINT: &str =
    "Opens the folder of the file this machine wrote last, with the file selected.";
const SHOWS_WHY: &str = super::jobs::MISSING;
/// The meta line of a job's machine that is no longer in the list.
pub const GONE: &str = "This machine is no longer in your list. Its job can still be stopped.";
const DOT_HINT: &str = "Magenta: cutting. Amber: waiting for you, also a plotter that needs a reset or waits for Eject. Green: ready. An empty ring: not connected.";

/// The indicator's name and text for `c`: the title while nothing is
/// going on, else what cuts and what waits.
pub fn indicator_label(c: &Counts) -> String {
    match (c.cutting, c.waiting) {
        (0, 0) => TITLE.to_string(),
        (n, 0) => cutting(n),
        (0, m) => waiting_part(m).trim_start_matches(" \u{b7} ").to_string(),
        (n, m) => format!("{}{}", cutting(n), waiting_part(m)),
    }
}

fn cutting(n: usize) -> String {
    format!("{n} cutting")
}

/// The waiting part of the indicator: " · <m> waiting for you".
pub fn waiting_part(m: usize) -> String {
    format!(" \u{b7} {m} waiting for you")
}

/// The footer's button to the jobs list.
pub fn all_jobs(n: usize) -> String {
    format!("All jobs ({n})")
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

/// The line of a running step of a job with several: "step 1 of 2 · 42%".
pub fn step_line(step: usize, count: usize, progress: f64) -> String {
    of_step(step, count, &percent(progress))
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
/// The cutting line of a job past its estimate.
pub const SOON: &str = "Cutting, should be done soon";
/// The line of a job paused on the plotter's touchscreen while FlatCraft
/// watches it cut.
pub const PAUSED_ON_PLOTTER: &str = "Paused on the plotter. Go on or cancel on its touchscreen.";
/// The card of the sent and cutting lines.
pub const WATCH_CARD: &str = "Sent counts the bytes that went down the cable. Cutting is what the plotter does with them: it has a buffer and cuts on after the last byte. FlatCraft keeps asking it until it says it is done. The time left is a guess from the paths and the speed, like a GPS arrival time.";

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

/// The cutting line of a job to a plotter over USB with `seconds` left
/// by the estimate: [`SOON`] at 0.
pub fn cut_left(seconds: f64) -> String {
    if seconds <= 0.0 {
        return SOON.to_string();
    }
    if seconds < 60.0 {
        return "Cutting, less than a minute left (estimate)".to_string();
    }
    let minutes = (seconds / 60.0).ceil() as u64;
    if minutes < 60 {
        format!("Cutting, about {minutes} min left (estimate)")
    } else if minutes.is_multiple_of(60) {
        format!("Cutting, about {} h left (estimate)", minutes / 60)
    } else {
        format!(
            "Cutting, about {} h {} min left (estimate)",
            minutes / 60,
            minutes % 60
        )
    }
}

/// The time left of a running job, rounded up to minutes.
pub fn time_left(seconds: f64) -> String {
    if seconds < 60.0 {
        "less than a minute left".to_string()
    } else {
        format!("about {} min left", (seconds / 60.0).ceil() as u64)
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
    /// Running jobs.
    pub cutting: usize,
    /// Jobs at a start check, waiting for a folder, or paused.
    pub waiting: usize,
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
    /// Every job of the runner, oldest first, as last read.
    jobs: Vec<JobView>,
    /// The jobs that had ended at the last read.
    ended: HashSet<JobId>,
    /// The thumbnails of the jobs shown, by job.
    thumbs: HashMap<JobId, egui::TextureHandle>,
    /// Whether each file shown is still there, checked once per opening
    /// of the panel, not every frame.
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
        for j in &self.jobs {
            match j.state {
                JobState::Running { .. } => c.cutting += 1,
                JobState::Waiting(_) | JobState::Paused { .. } => c.waiting += 1,
                _ => {}
            }
        }
        c
    }

    /// Every job of the runner, oldest first, as last read.
    pub(crate) fn jobs(&self) -> Vec<JobView> {
        self.jobs.clone()
    }

    fn thumb(&mut self, ctx: &egui::Context, job: &JobView) -> Option<egui::TextureHandle> {
        if let Some(t) = self.thumbs.get(&job.id) {
            return Some(t.clone());
        }
        if job.thumbnail.is_empty() {
            return None;
        }
        let p = tiny_skia::Pixmap::decode_png(&job.thumbnail).ok()?;
        let image = egui::ColorImage::from_rgba_premultiplied(
            [p.width() as usize, p.height() as usize],
            p.data(),
        );
        let tex = ctx.load_texture(
            format!("flatcraft-machines-job-{}", job.id.0),
            image,
            egui::TextureOptions::LINEAR,
        );
        self.thumbs.insert(job.id, tex.clone());
        Some(tex)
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
enum Do {
    Job(JobAsk),
    Reveal(PathBuf),
    Manage,
    AllJobs,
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
    /// The start check, or the check before the next step.
    OpenCheck,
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
    Cutting,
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
            // It cuts, from another window.
            Plug::SendingElsewhere => Status::Cutting,
        }
    }
}

/// One machine as its card shows it.
struct Card {
    id: MachineId,
    name: String,
    tag: String,
    meta: String,
    status: Status,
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
    /// The active jobs, oldest first: the first is the current one.
    jobs: Vec<JobView>,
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

/// The cards of the session's machines, with the jobs `jobs`.
fn cards(app: &FlatCraftApp, jobs: &[JobView]) -> Vec<Card> {
    let now = (app.wall_clock)();
    let s = lock(&app.session);
    // Lock order: session, watch. Only the last listing is read here.
    let watch = flatcraft_engine::devices::lock(&s.devices);
    let developer = s.prefs.developer;
    let mut out = Vec::new();
    let mut seen: HashSet<&MachineId> = HashSet::new();
    for m in &s.machines.list {
        let Ok(profile) = s.profiles.plotter(&m.profile_id) else {
            continue;
        };
        seen.insert(&m.id);
        let kind = machines::kind(&profile);
        let mine: Vec<&JobView> = jobs.iter().filter(|j| j.machine == m.id).collect();
        let active = active_of(&mine);
        // A hidden test machine shows while it has a job, so it can be
        // stopped.
        if kind == MachineKind::Test && !developer && active.is_empty() {
            continue;
        }
        let file = mine
            .iter()
            .rev()
            .find(|j| !j.state.is_active())
            .filter(|j| j.state == JobState::Done)
            .and_then(|j| j.files.first().cloned());
        let sending = app.devices.sending.contains(&m.id);
        let elsewhere = app.devices.elsewhere.contains(&m.id);
        let plug =
            (kind == MachineKind::Usb).then(|| Plug::of(&watch, m, &profile, sending, elsewhere));
        // A mark of a job that is being sent is that job's own: not shown.
        let mark = plug.and(shown_mark(m, sending, elsewhere));
        let reset = mark == Some(MarkKind::PowerCycle);
        let (meta, meta_card) = match plug {
            Some(plug) => usb_meta(m, plug, now, mark.is_some()),
            None => (meta(m, kind, &profile, &s.materials.data, now), None),
        };
        out.push(Card {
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
            jobs: active,
            file,
        });
    }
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
            jobs: active,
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
    if active
        .iter()
        .any(|j| matches!(j.state, JobState::Running { .. }))
    {
        Status::Cutting
    } else if active
        .iter()
        .any(|j| matches!(j.state, JobState::Waiting(_) | JobState::Paused { .. }))
    {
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

/// The status dot: filled for cutting, waiting and ready, an empty ring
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
        Status::Cutting => Some(t.accent_cut),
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
        Status::Cutting => "Cutting",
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

/// A job's thumbnail, [`metrics::CONTROL`] square.
fn thumb(ui: &mut Ui, t: &Tokens, tex: Option<egui::TextureHandle>) {
    let size = egui::Vec2::splat(metrics::CONTROL);
    match tex {
        Some(tex) => {
            ui.add(
                egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), size))
                    .fit_to_exact_size(size)
                    .corner_radius(t.radius),
            );
        }
        None => {
            let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            ui.painter().rect_filled(rect, t.radius, t.surface);
        }
    }
}

/// The current job of a card: its name, state, progress, steps and
/// buttons.
fn current(
    ui: &mut Ui,
    t: &Tokens,
    tex: Option<egui::TextureHandle>,
    j: &JobView,
    out: &mut Vec<Do>,
) {
    ui.horizontal(|ui| {
        thumb(ui, t, tex);
        ui.label(RichText::new(&j.name).color(t.text).strong());
    });
    let count = j.steps.len();
    let progress = match j.state {
        JobState::Running { progress, .. } | JobState::Paused { progress, .. } => Some(progress),
        _ => None,
    };
    if let Some(p) = progress {
        ui.add(
            egui::ProgressBar::new(p.clamp(0.0, 1.0) as f32)
                .desired_height(metrics::SPACE_4)
                .fill(t.accent_cut),
        );
    }
    match &j.state {
        JobState::Running {
            step,
            progress,
            left_s,
            phase,
        } if j.usb => {
            watch_lines(ui, t, *step, count, *progress, *left_s, *phase);
        }
        JobState::Running {
            step,
            progress,
            left_s,
            ..
        } => {
            ui.horizontal(|ui| {
                let line = if count > 1 {
                    step_line(*step, count, *progress)
                } else {
                    percent(*progress)
                };
                ui.label(RichText::new(line).color(t.text));
                ui.label(RichText::new(time_left(*left_s)).color(t.text_dim));
            });
        }
        JobState::Paused { step, progress } => {
            let line = if count > 1 {
                format!("Paused at {}", step_line(*step, count, *progress))
            } else {
                format!("Paused at {}", percent(*progress))
            };
            ui.label(RichText::new(line).color(t.warn_text));
        }
        JobState::Waiting(c) => {
            let text = match c.reason {
                CheckReason::Folder => WAITING_FOLDER,
                CheckReason::NextStep => WAITING_STEP,
                _ => WAITING_CHECK,
            };
            ui.label(RichText::new(text).color(t.warn_text));
        }
        JobState::Preparing => {
            ui.label(RichText::new(PREPARING).color(t.text_dim));
        }
        JobState::Queued => {
            ui.label(RichText::new(QUEUED).color(t.text_dim));
        }
        _ => {}
    }
    if count > 1 {
        steps(ui, t, j);
    }
    for ask in job_buttons(ui, j) {
        out.push(Do::Job(ask));
    }
}

/// The two lines of a running job to a plotter over USB: what was sent
/// ("Sent 45%", or [`SENT_ALL`]) and what the plotter does (the time left
/// by the estimate, or [`PAUSED_ON_PLOTTER`]), both with
/// [`WATCH_CARD`].
fn watch_lines(
    ui: &mut Ui,
    t: &Tokens,
    step: usize,
    count: usize,
    progress: f64,
    left_s: f64,
    phase: JobPhase,
) {
    let sent = sent_of_step(step, count, progress);
    let (cut, ink) = match phase {
        JobPhase::PausedOnPlotter => (PAUSED_ON_PLOTTER.to_string(), t.warn_text),
        JobPhase::Sending | JobPhase::Cutting => (cut_left(left_s), t.text_dim),
    };
    for (line, color) in [(sent, t.text), (cut, ink)] {
        let r = ui.add(
            egui::Label::new(RichText::new(&line).color(color))
                .wrap()
                .sense(egui::Sense::hover()),
        );
        card(&r, &line, WATCH_CARD, None, false);
    }
}

/// The buttons of a job that is not finished, in a row: Pause or Resume
/// and Stop while it runs; the way back to a wait (the start check, the
/// next step's check, the folder picker) with Stop or Cancel; Cancel
/// while it is in line. Returns what was clicked. The Machines panel and
/// the jobs list share them.
pub(crate) fn job_buttons(ui: &mut Ui, j: &JobView) -> Vec<JobAsk> {
    let mut out = Vec::new();
    let mut ask = |verb| out.push(JobAsk::new(verb, j));
    // Stop cannot halt a plotter over USB: its card says what it reaches.
    let stop_hint = if j.usb { STOP_USB_HINT } else { STOP_HINT };
    ui.horizontal(|ui| match &j.state {
        JobState::Running { .. } => {
            if button(ui, PAUSE, PAUSE_HINT, j.pause_refused) {
                ask(JobVerb::Pause);
            }
            if button(ui, STOP, stop_hint, None) {
                ask(JobVerb::Stop);
            }
        }
        JobState::Paused { .. } => {
            if button(ui, RESUME, RESUME_HINT, None) {
                ask(JobVerb::Resume);
            }
            if button(ui, STOP, stop_hint, None) {
                ask(JobVerb::Stop);
            }
        }
        JobState::Waiting(c) => {
            match c.reason {
                CheckReason::Folder => {
                    if button(
                        ui,
                        super::toasts::PICK_FOLDER,
                        super::toasts::PICK_FOLDER_CARD,
                        None,
                    ) {
                        ask(JobVerb::PickFolder);
                    }
                }
                CheckReason::NextStep => {
                    if button(ui, CONTINUE, CONTINUE_HINT, None) {
                        ask(JobVerb::OpenCheck);
                    }
                }
                _ => {
                    if button(
                        ui,
                        super::start_check::OPEN_AGAIN,
                        super::start_check::OPEN_AGAIN_CARD,
                        None,
                    ) {
                        ask(JobVerb::OpenCheck);
                    }
                }
            }
            if ran(j) {
                if button(ui, STOP, stop_hint, None) {
                    ask(JobVerb::Stop);
                }
            } else if button(ui, CANCEL, CANCEL_HINT, None) {
                ask(JobVerb::Cancel);
            }
        }
        JobState::Preparing | JobState::Queued if button(ui, CANCEL, CANCEL_HINT, None) => {
            ask(JobVerb::Cancel);
        }
        _ => {}
    });
    out
}

/// The steps of a job with several: done ones struck through, the
/// running one strong.
fn steps(ui: &mut Ui, t: &Tokens, j: &JobView) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
        for (name, state) in &j.steps {
            let text = RichText::new(name);
            let text = match state {
                StepState::Done => text.strikethrough().color(t.text_dim),
                StepState::Running => text.strong().color(t.text),
                StepState::Failed | StepState::Stopped => text.color(t.warn_text),
                StepState::Pending => text.color(t.text),
            };
            ui.label(text);
        }
    });
}

/// One row of a machine's queue: thumbnail, name and, on hover, Cancel.
fn queued(
    ui: &mut Ui,
    t: &Tokens,
    tex: Option<egui::TextureHandle>,
    j: &JobView,
    out: &mut Vec<Do>,
) {
    let id = egui::Id::unique(("flatcraft-machines-queued", j.id.0));
    let hovered = ui.ctx().data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let row = ui.horizontal(|ui| {
        thumb(ui, t, tex);
        ui.label(RichText::new(&j.name).color(t.text));
        if hovered {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if button(ui, CANCEL, CANCEL_HINT, None) {
                    out.push(Do::Job(JobAsk::new(JobVerb::Cancel, j)));
                }
            });
        }
    });
    let now = ui.rect_contains_pointer(row.response.rect);
    if now != hovered {
        ui.ctx().data_mut(|d| d.insert_temp(id, now));
        ui.ctx().request_repaint();
    }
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

/// One machine's card.
fn machine_card(ui: &mut Ui, t: &Tokens, panel: &mut MachinesPanel, c: &Card, out: &mut Vec<Do>) {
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
                ui.label(
                    RichText::new(&c.name)
                        .font(metrics::section_title())
                        .color(ink),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(&c.tag)
                            .font(metrics::caption())
                            .color(t.text_dim),
                    );
                    if let Some(text) = c.untested {
                        untested(ui, t, text);
                    }
                });
            });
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
            match c.jobs.split_first() {
                Some((head, rest)) => {
                    let tex = panel.thumb(ui.ctx(), head);
                    current(ui, t, tex, head, out);
                    if !rest.is_empty() {
                        ui.label(
                            RichText::new(QUEUE)
                                .font(metrics::caption())
                                .color(t.text_dim),
                        );
                        for j in rest {
                            let tex = panel.thumb(ui.ctx(), j);
                            queued(ui, t, tex, j, out);
                        }
                    }
                }
                None if !dim && c.mark.is_none() => {
                    ui.label(RichText::new(NO_JOB).color(t.text_dim));
                }
                None => {}
            }
            if let Some(file) = &c.file {
                let there = *panel
                    .exists
                    .entry(file.clone())
                    .or_insert_with(|| file.exists());
                let why = (!there).then_some(SHOWS_WHY);
                if button(ui, super::files::show_in_label(), SHOW_HINT, why) {
                    out.push(Do::Reveal(file.clone()));
                }
            }
        });
}

/// The content of the open panel: its header with the fold button, the
/// machine cards in a scroll area and the footer row. Never call it while
/// holding the session lock.
pub(crate) fn content(ui: &mut Ui, app: &mut FlatCraftApp) {
    let t = app.tokens;
    // "All jobs (n)" counts the rows as they are now, also in the frame
    // the panel opened.
    app.pump_jobs();
    let jobs = app.ui.machines.jobs.clone();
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
                ui.push_id(&c.id.0, |ui| machine_card(ui, &t, panel, c, &mut out));
            }
        });
    let mut footer = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("flatcraft-machines-footer")
            .max_rect(foot)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    if button(&mut footer, &all_jobs(count), ALL_JOBS_HINT, None) {
        out.push(Do::AllJobs);
    }
    if button(&mut footer, MANAGE, MANAGE_HINT, None) {
        out.push(Do::Manage);
    }
    ui.advance_cursor_after_rect(foot);
    panel.asked.extend(out);
    // Forget the thumbnails of jobs no longer shown.
    let shown_ids: HashSet<JobId> = cards
        .iter()
        .flat_map(|c| c.jobs.iter().map(|j| j.id))
        .collect();
    panel.thumbs.retain(|id, _| shown_ids.contains(id));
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
        p.jobs = runner.jobs();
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
                Do::Job(ask) => self.act_on_job(ask),
                Do::Reveal(file) => self.apply(ctx, vec![Action::Reveal(file)]),
                Do::Manage => self.ui.manage.show(),
                // The list opens over the workspace; the panel stays as
                // it is.
                Do::AllJobs => self.ui.jobs_list.show(),
                Do::Reset(id) => self.clear_reset_mark(&id),
                Do::Eject(id) => self.clear_eject_mark(&id),
            }
        }
        ctx.request_repaint();
    }

    /// Does what a job's button asked for, in the Machines panel or the
    /// jobs list. The job is read again first (the session lock only to
    /// reach the runner): when it moved on since the button was drawn,
    /// nothing happens and the next frame shows its new buttons. Stop
    /// asks first, and so does Cancel of a job that ran a step; a
    /// question never opens over another dialog. Resume and the way back
    /// to a check show the job in Jobs ([`FlatCraftApp::show_job`]). Cancel forgets a watched send
    /// only when the job really ended Cancelled.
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
            if !super::dialog_open(app) {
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
                runner.resume(id);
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
            JobVerb::OpenCheck => self.show_job(id),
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
/// going on, else what cuts and what waits. It looks pressed while the
/// panel is `open`. Returns its response.
pub fn indicator(ui: &mut Ui, t: &Tokens, counts: Counts, open: bool) -> egui::Response {
    let label = indicator_label(&counts);
    if counts == Counts::default() {
        return icon_toggle(
            ui,
            Icon::Machines,
            IconLook::Flat,
            TITLE,
            INDICATOR_HINT,
            open,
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
                cutting: 0,
                waiting: m,
            }),
            0.0,
            format(t.warn_text),
        ),
        (n, 0) => job.append(&cutting(n), 0.0, format(t.text)),
        (n, m) => {
            job.append(&cutting(n), 0.0, format(t.text));
            job.append(&waiting_part(m), 0.0, format(t.warn_text));
        }
    }
    // Flat until the pointer is on it, framed while the panel is open.
    let r = ui.add(
        egui::Button::image_and_text(image, job)
            .frame_when_inactive(open)
            .selected(open),
    );
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &label));
    set_name(ui, &r, &label);
    card(&r, TITLE, INDICATOR_HINT, None, false);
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
            assert_eq!(idle_status(Plug::SendingElsewhere, mark), Status::Cutting);
        }
        let reset = Some(MarkKind::PowerCycle);
        assert_eq!(idle_status(Plug::Connected, reset), Status::NeedsReset);
        assert_eq!(idle_status(Plug::Connected, None), Status::Ready);
    }
}
