//! The Machines panel and its indicator in the app bar.
//!
//! The indicator sits before the Settings button in every workspace: the
//! machines icon alone while nothing is going on, else "<n> cutting" and
//! " · <m> waiting for you" (in `warn_text`). A click opens or closes the
//! panel.
//!
//! The panel slides over the right side of the window, under the app bar,
//! [`metrics::MACHINES_PANEL_W`] wide; nothing in the layout moves. It
//! closes with its ×, Escape or the indicator. One card per machine: a
//! status dot, the name, a tag for the kind and a meta line; the current
//! job with its progress, its steps and Pause, Resume or Stop; the queue
//! with Cancel; after a file job, the button that shows the file. A job
//! that waits for the person offers the way back to its question: the
//! start check, or the folder picker. Stop asks first.
//!
//! The jobs are read from the runner only when it changed
//! ([`JobRunner::revision`]); a job that ended makes the window read
//! `machines.toml` again, which the runner wrote (the last use, a
//! remembered folder). Every runner call is made after drawing, with the
//! session lock released.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use egui::{RichText, Ui};
use flatcraft_device::Protocol;
use flatcraft_device::profile::ExportFile;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{CheckReason, JobState, JobView, StepState};
use flatcraft_engine::machines::{self, Machine, MachineId, MachineKind, SaveTo};

use super::dialog::{Answer, Dialog, Kind};
use super::groups::card;
use super::icons::Icon;
use super::metrics;
use super::settings::set_name;
use super::theme::Tokens;
use super::{Action, FlatCraftApp, IconLook, icon_button, lock};

// ---------------------------------------------------------------- texts

/// The panel's title, and the indicator's name while nothing is going on.
pub const TITLE: &str = "Machines";
/// The indicator's hover card.
pub const INDICATOR_HINT: &str = "See what each machine is doing, pause or stop a job and manage your machines. While jobs are going, it counts the machines that cut right now and the jobs that wait for you (a start check, a folder to pick, a pause). Click to open or close the panel.";
/// The accessible name of the panel's ×.
pub const CLOSE_NAME: &str = "Close Machines";
const CLOSE_HINT: &str =
    "Closes this panel. Escape or the Machines button in the bar close it too. Your jobs go on.";
pub const MANAGE: &str = super::manage_machines::OPEN;
const MANAGE_HINT: &str = super::manage_machines::OPEN_HINT;
const ALL_JOBS_HINT: &str =
    "The list of every job, also the ones that ended, with their files and ratings.";
/// Why "All jobs" is dimmed.
pub const ALL_JOBS_WHY: &str = "The full jobs list is not ready yet. The cards above show what each machine does now and what waits.";
pub const PAUSE: &str = "Pause";
const PAUSE_HINT: &str = "Holds the job at the next safe point, between two commands. The machine keeps the mat. Resume goes on from there.";
pub const RESUME: &str = "Resume";
const RESUME_HINT: &str = "Goes on with the paused job. On a machine with a knife, the start check comes first, since the mat may have been touched.";
pub const STOP: &str = "Stop";
const STOP_HINT: &str = "Ends this job here. FlatCraft asks first. The steps that did not run are dropped, and the cut stays unfinished.";
pub const CANCEL: &str = "Cancel";
const CANCEL_HINT: &str =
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
const PREPARING: &str = "Getting ready...";
const QUEUED: &str = "Next in line";
/// The heading of a machine's queue.
pub const QUEUE: &str = "Up next";
const NO_JOB: &str = "Nothing to do. Send a job from Cut.";
const SHOW_HINT: &str =
    "Opens the folder of the file this machine wrote last, with the file selected.";
const SHOWS_WHY: &str = "The file was moved or deleted.";
/// The meta line of a job's machine that is no longer in the list.
pub const GONE: &str = "This machine is no longer in your list. Its job can still be stopped.";
const DOT_HINT: &str =
    "Magenta: cutting. Amber: waiting for you. Green: ready. An empty ring: not connected.";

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

/// The line of a running step of a job with several: "step 1 of 2 · 42%".
pub fn step_line(step: usize, count: usize, progress: f64) -> String {
    format!("step {} of {count} \u{b7} {}", step + 1, percent(progress))
}

fn percent(progress: f64) -> String {
    format!("{:.0}%", (progress.clamp(0.0, 1.0) * 100.0).floor())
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
}

/// The Machines panel's state in the window.
#[derive(Default)]
pub struct MachinesPanel {
    /// The panel is open (it may still slide).
    pub open: bool,
    /// Where the panel was drawn last frame; `None` while it is closed.
    pub rect: Option<egui::Rect>,
    /// The open Stop question.
    pub stop: Option<StopAsk>,
    /// At the end of the last frame a text field, a list or a menu had
    /// the keyboard: egui drops that focus on Escape before the next
    /// frame runs, so that Escape was theirs, not the panel's.
    pub keys_taken: bool,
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
            .field("open", &self.open)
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

    /// How many jobs the runner knows, ended ones too.
    pub fn job_count(&self) -> usize {
        self.jobs.len()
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

/// What the person asked for in the panel this frame.
#[derive(Debug, Clone, PartialEq)]
enum Do {
    Close,
    Pause(JobId),
    Resume(JobId),
    AskStop(JobId, String),
    Cancel(JobId),
    OpenCheck(JobId),
    PickFolder(JobId),
    Reveal(PathBuf),
    Manage,
}

// ---------------------------------------------------------------- cards

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Cutting,
    Waiting,
    Ready,
    NotConnected,
}

/// One machine as its card shows it.
struct Card {
    id: MachineId,
    name: String,
    tag: String,
    meta: String,
    status: Status,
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
        out.push(Card {
            id: m.id.clone(),
            name: m.name.clone(),
            tag: tag(kind, &profile),
            meta: meta(m, kind, &profile, &s.profiles, now),
            status: status_of(&active, kind == MachineKind::Usb),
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
            status: status_of(&active, false),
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

/// The status of a machine with the jobs `active`; `usb` for a plotter
/// that is not connected while it has no job.
pub(crate) fn status_of(active: &[JobView], usb: bool) -> Status {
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
    } else if usb {
        Status::NotConnected
    } else {
        Status::Ready
    }
}

/// The meta line of machine `m`: where a file machine saves, when a
/// plotter was used last, what the test machine cut last.
fn meta(
    m: &Machine,
    kind: MachineKind,
    profile: &flatcraft_device::PlotterProfile,
    store: &flatcraft_device::ProfileStore,
    now: std::time::SystemTime,
) -> String {
    match kind {
        MachineKind::Usb => not_connected(
            m.remembered
                .last_used
                .as_deref()
                .and_then(|w| ago(w, now))
                .as_deref(),
        ),
        MachineKind::File | MachineKind::Export => match &m.save_to {
            SaveTo::Ask => "Asks where to save each file".to_string(),
            SaveTo::Remember(None) => "Asks where to save at the first send".to_string(),
            SaveTo::Remember(Some(p)) => format!("Saves to {}", p.display()),
        },
        MachineKind::Test => {
            let material = m.remembered.material_id.as_deref().map(|id| {
                store
                    .material(id)
                    .map_or_else(|_| id.to_string(), |x| x.name)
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
        Status::Waiting => Some(t.warn),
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
    let ran = j.steps.iter().any(|(_, s)| *s != StepState::Pending);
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
    ui.horizontal(|ui| match &j.state {
        JobState::Running { .. } => {
            if button(ui, PAUSE, PAUSE_HINT, None) {
                out.push(Do::Pause(j.id));
            }
            if button(ui, STOP, STOP_HINT, None) {
                out.push(Do::AskStop(j.id, j.name.clone()));
            }
        }
        JobState::Paused { .. } => {
            if button(ui, RESUME, RESUME_HINT, None) {
                out.push(Do::Resume(j.id));
            }
            if button(ui, STOP, STOP_HINT, None) {
                out.push(Do::AskStop(j.id, j.name.clone()));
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
                        out.push(Do::PickFolder(j.id));
                    }
                }
                CheckReason::NextStep => {
                    if button(ui, CONTINUE, CONTINUE_HINT, None) {
                        out.push(Do::OpenCheck(j.id));
                    }
                }
                _ => {
                    if button(
                        ui,
                        super::start_check::OPEN_AGAIN,
                        super::start_check::OPEN_AGAIN_CARD,
                        None,
                    ) {
                        out.push(Do::OpenCheck(j.id));
                    }
                }
            }
            if ran {
                if button(ui, STOP, STOP_HINT, None) {
                    out.push(Do::AskStop(j.id, j.name.clone()));
                }
            } else if button(ui, CANCEL, CANCEL_HINT, None) {
                out.push(Do::Cancel(j.id));
            }
        }
        JobState::Preparing | JobState::Queued if button(ui, CANCEL, CANCEL_HINT, None) => {
            out.push(Do::Cancel(j.id));
        }
        _ => {}
    });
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
                    out.push(Do::Cancel(j.id));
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
                });
            });
            ui.add(egui::Label::new(RichText::new(&c.meta).color(t.text_dim)).wrap());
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
                None if !dim => {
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

/// Draws the panel when it is open (or still sliding) and returns what
/// the person asked for.
fn draw(ctx: &egui::Context, app: &mut FlatCraftApp) -> Vec<Do> {
    let mut out = Vec::new();
    let reduce = (app.reduce_motion)();
    let id = egui::Id::unique("flatcraft-machines-panel");
    let shown = if reduce {
        if app.ui.machines.open { 1.0 } else { 0.0 }
    } else {
        ctx.animate_bool_with_time(id, app.ui.machines.open, 0.15)
    };
    if shown <= 0.0 {
        app.ui.machines.rect = None;
        // The next opening looks at the files again.
        app.ui.machines.exists.clear();
        return out;
    }
    let t = app.tokens;
    let jobs = app.ui.machines.jobs.clone();
    let cards = cards(app, &jobs);
    let screen = ctx.content_rect();
    let top = screen.top() + super::app_bar::BAR_HEIGHT;
    let w = metrics::MACHINES_PANEL_W;
    let left = screen.right() - w * shown;
    let rect = egui::Rect::from_min_size(
        egui::pos2(left, top),
        egui::vec2(w, (screen.bottom() - top).max(0.0)),
    );
    app.ui.machines.rect = Some(rect);
    let panel = &mut app.ui.machines;
    let count = panel.job_count();
    egui::Area::new(id)
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .movable(false)
        .show(ctx, |ui| {
            // The panel takes every click on it: nothing falls through to
            // the canvas.
            ui.interact(rect, id.with("background"), egui::Sense::click());
            ui.painter().rect_filled(rect, 0.0, t.panel);
            ui.painter().vline(
                rect.left(),
                rect.y_range(),
                egui::Stroke::new(metrics::HAIRLINE, t.border),
            );
            ui.set_min_size(rect.size());
            ui.set_max_size(rect.size());
            egui::Frame::new()
                .inner_margin(metrics::panel_margin())
                .show(ui, |ui| {
                    ui.set_width(w - 2.0 * metrics::PANEL_PAD_X);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(TITLE).font(metrics::heading()).color(t.text));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let x = icon_button(
                                ui,
                                Icon::Close,
                                IconLook::Flat,
                                CLOSE_NAME,
                                CLOSE_HINT,
                                None,
                            );
                            if x.clicked() {
                                out.push(Do::Close);
                            }
                        });
                    });
                    ui.add_space(metrics::SPACE_8);
                    let footer = metrics::ROW + metrics::SPACE_8;
                    let body = (ui.available_height() - footer).max(0.0);
                    egui::ScrollArea::vertical()
                        .max_height(body)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = metrics::SPACE_8;
                            for c in &cards {
                                ui.push_id(&c.id.0, |ui| machine_card(ui, &t, panel, c, &mut out));
                            }
                        });
                    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                        ui.horizontal(|ui| {
                            let all = all_jobs(count);
                            let r = ui.add_enabled(false, egui::Button::new(&all));
                            card(&r, &all, ALL_JOBS_HINT, Some(ALL_JOBS_WHY), false);
                            set_name(ui, &r, &all);
                            if button(ui, MANAGE, MANAGE_HINT, None) {
                                out.push(Do::Manage);
                            }
                        });
                    });
                });
        });
    // Forget the thumbnails of jobs no longer shown.
    let shown_ids: HashSet<JobId> = cards
        .iter()
        .flat_map(|c| c.jobs.iter().map(|j| j.id))
        .collect();
    app.ui
        .machines
        .thumbs
        .retain(|id, _| shown_ids.contains(id));
    out
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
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

    /// Draws the panel and does what the person asked for there, with
    /// the session lock released.
    pub(crate) fn machines_panel(&mut self, ctx: &egui::Context) {
        let asked = draw(ctx, self);
        if asked.is_empty() {
            return;
        }
        let runner = Arc::clone(&lock(&self.session).jobs);
        for a in asked {
            match a {
                Do::Close => self.ui.machines.open = false,
                Do::Pause(id) => runner.pause(id),
                Do::Resume(id) => {
                    runner.resume(id);
                    // The person's own click: on a knife machine the
                    // start check opens at once.
                    self.ui.start_check.ask(id);
                }
                Do::AskStop(job, name) => {
                    if !super::modal_open(self) {
                        self.ui.machines.stop = Some(StopAsk { job, name });
                    }
                }
                Do::Cancel(id) => {
                    // A job that already ran a step is stopped, not
                    // cancelled: that goes through Stop's question.
                    let view = runner.get(id);
                    let ran = view
                        .as_ref()
                        .is_some_and(|v| v.steps.iter().any(|(_, s)| *s != StepState::Pending));
                    match view {
                        Some(v) if ran && v.state.is_active() => {
                            if !super::modal_open(self) {
                                self.ui.machines.stop = Some(StopAsk {
                                    job: id,
                                    name: v.name,
                                });
                            }
                        }
                        _ => {
                            runner.cancel(id);
                            if runner
                                .get(id)
                                .is_some_and(|v| v.state == JobState::Cancelled)
                            {
                                self.sends.forget(id);
                            }
                        }
                    }
                }
                Do::OpenCheck(id) => self.ui.start_check.ask(id),
                Do::PickFolder(id) => self.sends.ask_first(id),
                Do::Reveal(file) => self.apply(ctx, vec![Action::Reveal(file)]),
                Do::Manage => self.ui.manage.show(),
            }
        }
        ctx.request_repaint();
    }

    /// Shows Stop's question while it is open, and stops the job when the
    /// person confirms. Not while the start check or the outcome question
    /// is open: one dialog at a time. Enter and Escape keep going.
    pub(crate) fn stop_question(&mut self, ctx: &egui::Context) {
        let Some(ask) = self.ui.machines.stop.clone() else {
            return;
        };
        if self.ui.start_check.open.is_some() || self.ui.outcome.is_some() {
            return;
        }
        let t = self.tokens;
        // Enter and Escape keep going: only a click stops the job.
        let answer = Dialog::new("flatcraft-stop-job", Kind::Warning, stop_title(&ask.name))
            .about(ask.job.0)
            .safe_default()
            .body(STOP_BODY)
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
/// going on, else what cuts and what waits. Returns its response.
pub fn indicator(ui: &mut Ui, t: &Tokens, counts: Counts) -> egui::Response {
    let label = indicator_label(&counts);
    if counts == Counts::default() {
        return icon_button(
            ui,
            Icon::Machines,
            IconLook::Flat,
            TITLE,
            INDICATOR_HINT,
            None,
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
    let r = ui.add(egui::Button::image_and_text(image, job).frame_when_inactive(false));
    set_name(ui, &r, &label);
    card(&r, TITLE, INDICATOR_HINT, None, false);
    r
}
