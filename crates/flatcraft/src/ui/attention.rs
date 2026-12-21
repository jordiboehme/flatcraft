//! A waiting job you notice: while a job waits for the person (a start
//! check of any reason, a folder pick, the Eject and power-cycle questions
//! of a check), the window title says so, and a wait that lasted
//! [`ATTENTION_AFTER`] with the window in the background asks the system
//! for attention once (one bounce of the Dock icon on macOS, a flash of
//! the taskbar button on Windows). No notification, no permission, no
//! nagging: one request per wait, never again for the same wait.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How long a wait lasts, with the window in the background all that
/// time, before the system is asked for attention.
pub const ATTENTION_AFTER: Duration = Duration::from_secs(600);
/// The window title while nothing waits.
pub const TITLE: &str = "FlatCraft";
/// What goes before [`TITLE`] while a job waits for the person.
pub const WAITING_PREFIX: &str = "Waiting: ";

/// Which wait: the job, its step and the kind of its check
/// ([`crate::ui::start_check::key`]). A later check of the same job is a
/// new wait.
pub type WaitKey = crate::ui::start_check::Key;

/// What the window title shows and which waits asked for attention.
#[derive(Debug, Default)]
pub struct Attention {
    /// The title sent last; `None`: the window's own, [`TITLE`].
    shown: Option<String>,
    /// Each wait seen, with the time it was first seen.
    since: HashMap<WaitKey, Instant>,
    /// The waits that asked already: never again.
    asked: HashSet<WaitKey>,
    /// When the window lost the focus; `None` while it has it.
    away_since: Option<Instant>,
    /// The runner revision `waits` was read at.
    scanned: Option<u64>,
    /// The waits at `scanned`.
    waits: Vec<WaitKey>,
}

/// What one frame does about the waits.
#[derive(Debug, Default, PartialEq)]
pub struct Step {
    /// The title to send, only when it changed.
    pub title: Option<String>,
    /// Ask the system for attention now.
    pub ask: bool,
    /// Paint again by then, so the 10 minutes pass without any input.
    pub repaint_in: Option<Duration>,
}

impl Attention {
    /// `waits`: the keys of the jobs waiting for the person now;
    /// `focused`: the window has the focus.
    ///
    /// The title is [`WAITING_PREFIX`] + [`TITLE`] while any wait exists,
    /// else [`TITLE`]. A wait asks once when it lasted [`ATTENTION_AFTER`]
    /// with the window unfocused all that time: its clock starts at the
    /// later of the wait's start and the last focus loss. A wait that asked
    /// never asks again, also after the focus comes back and goes again; a
    /// wait that is gone is forgotten.
    pub fn step(&mut self, waits: &[WaitKey], focused: bool, now: Instant) -> Step {
        let mut out = Step::default();
        let title = if waits.is_empty() {
            TITLE.to_string()
        } else {
            format!("{WAITING_PREFIX}{TITLE}")
        };
        if self.shown.as_deref().unwrap_or(TITLE) != title {
            self.shown = Some(title.clone());
            out.title = Some(title);
        }
        self.since.retain(|k, _| waits.contains(k));
        self.asked.retain(|k| waits.contains(k));
        for k in waits {
            self.since.entry(*k).or_insert(now);
        }
        if focused {
            self.away_since = None;
            return out;
        }
        let away = *self.away_since.get_or_insert(now);
        let mut due_now = Vec::new();
        for (k, since) in &self.since {
            if self.asked.contains(k) {
                continue;
            }
            let due = (*since).max(away) + ATTENTION_AFTER;
            match due.checked_duration_since(now) {
                Some(left) if !left.is_zero() => {
                    out.repaint_in = Some(out.repaint_in.map_or(left, |r| r.min(left)));
                }
                _ => due_now.push(*k),
            }
        }
        out.ask = !due_now.is_empty();
        self.asked.extend(due_now);
        out
    }

    /// The waits read at the runner's `revision`, when that is the one
    /// read last.
    pub(crate) fn waits_at(&self, revision: u64) -> Option<&[WaitKey]> {
        (self.scanned == Some(revision)).then_some(self.waits.as_slice())
    }

    /// The waits as read last ([`Self::scanned`]).
    pub(crate) fn waits(&self) -> &[WaitKey] {
        &self.waits
    }

    /// Keeps `waits` as read at the runner's `revision`.
    pub(crate) fn scanned(&mut self, revision: u64, waits: Vec<WaitKey>) {
        self.scanned = Some(revision);
        self.waits = waits;
    }
}

/// The notices that lead to Jobs: one per start check that began while
/// the person was outside Jobs ([`crate::ui::toasts::waits_notice`]), and
/// one per send of the person to a plotter that waits in line behind
/// another job ([`crate::ui::toasts::up_next_notice`]). Each goes when
/// what it says is over, and all go once the person is in Jobs, where the
/// rows say it.
#[derive(Debug, Default)]
pub struct Notices {
    /// The start checks seen so far, in Jobs or elsewhere, while they
    /// last: each gets one notice at most.
    seen: HashSet<WaitKey>,
    /// The notices shown: the toast's id and what it is about.
    shown: Vec<(u64, Notice)>,
}

/// What a notice is about.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Notice {
    /// This start check.
    Waits(WaitKey),
    /// This job, while it waits in line.
    UpNext(flatcraft_engine::jobs::JobId),
}

impl Notices {
    /// Keeps the toast `id` as the up-next notice of `job`.
    pub(crate) fn up_next(&mut self, id: u64, job: flatcraft_engine::jobs::JobId) {
        self.shown.push((id, Notice::UpNext(job)));
    }
}

// ---------------------------------------------------------------- app

impl super::FlatCraftApp {
    /// Says in the window title that a job waits for the person, and asks
    /// the system for attention once per wait that lasted
    /// [`ATTENTION_AFTER`] with the window in the background. Runs in every
    /// shown frame (`shell`, after the focus events were read) and in
    /// `logic`, which eframe also runs while the window is minimised or
    /// hidden: the repaint it asks for brings that pass at the 10-minute
    /// mark without any input. Only with a window (`has_ui`). Never call
    /// it while holding the session lock.
    pub(crate) fn pump_attention(&mut self, ctx: &egui::Context) {
        let (runner, has_ui) = {
            let s = super::lock(&self.session);
            (std::sync::Arc::clone(&s.jobs), s.has_ui)
        };
        if !has_ui {
            return;
        }
        let revision = runner.revision();
        if self.attention.waits_at(revision).is_none() {
            let waits = runner
                .jobs()
                .into_iter()
                .filter_map(|j| match &j.state {
                    flatcraft_engine::jobs::state::JobState::Waiting(c) => {
                        Some(crate::ui::start_check::key(j.id, c))
                    }
                    _ => None,
                })
                .collect();
            self.attention.scanned(revision, waits);
        }
        // eframe fills `focused`; without it (tests), the last focus event.
        let focused = ctx.input(|i| i.viewport().focused).unwrap_or(self.focused);
        let now = (self.clock)();
        let waits = self
            .attention
            .waits_at(revision)
            .unwrap_or_default()
            .to_vec();
        let step = self.attention.step(&waits, focused, now);
        if let Some(title) = step.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title));
        }
        if step.ask {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
        if let Some(d) = step.repaint_in {
            ctx.request_repaint_after(d);
        }
    }
}

impl super::FlatCraftApp {
    /// Shows a notice for each start check that began while the person
    /// was outside Jobs (D13), and takes notices away whose wait ended,
    /// whose job left the line, or all of them in Jobs. A notice never
    /// switches the workspace and never takes the keyboard. Folder waits
    /// have their own picker and toast ([`super::sends`]). Runs after
    /// [`Self::pump_attention`], which reads the waits. Never call it while
    /// holding the session lock.
    pub(crate) fn pump_wait_notices(&mut self) {
        let checks: Vec<WaitKey> = self
            .attention
            .waits()
            .iter()
            .copied()
            .filter(|k| k.2 != "folder")
            .collect();
        let fresh: Vec<WaitKey> = checks
            .iter()
            .copied()
            .filter(|k| !self.notices.seen.contains(k))
            .collect();
        if fresh.is_empty() && self.notices.shown.is_empty() {
            self.notices.seen.retain(|k| checks.contains(k));
            return;
        }
        let in_jobs = self.ui.workspace == super::Workspace::Jobs;
        let runner = std::sync::Arc::clone(&super::lock(&self.session).jobs);
        // The toasts closed by the person, or gone otherwise, are no
        // notices any more.
        let toasts: HashSet<u64> = self.ui.toasts.iter().map(|t| t.id).collect();
        let over: HashSet<u64> = self
            .notices
            .shown
            .iter()
            .filter(|(id, about)| {
                in_jobs
                    || !toasts.contains(id)
                    || match about {
                        Notice::Waits(k) => !checks.contains(k),
                        Notice::UpNext(job) => runner.get(*job).is_none_or(|j| {
                            j.state != flatcraft_engine::jobs::state::JobState::Queued
                        }),
                    }
            })
            .map(|(id, _)| *id)
            .collect();
        if !over.is_empty() {
            self.ui.toasts.retain(|t| !over.contains(&t.id));
            self.notices.shown.retain(|(id, _)| !over.contains(id));
        }
        self.notices.seen.retain(|k| checks.contains(k));
        for k in fresh {
            self.notices.seen.insert(k);
            if in_jobs {
                continue;
            }
            let Some(view) = runner.get(k.0) else {
                continue;
            };
            let frozen = runner.frozen(k.0);
            let name = self.shown_job_name(frozen.as_deref(), &view.name);
            let toast = super::Toast::info(super::toasts::waits_notice(&name, &view.machine_name))
                .with_action(super::toasts::ToastAction::ShowJob(k.0));
            self.notices.shown.push((toast.id, Notice::Waits(k)));
            self.toast(toast);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_engine::jobs::JobId;

    const A: WaitKey = (JobId(1), 0, "start");

    fn at(t0: Instant, secs: u64) -> Instant {
        t0 + Duration::from_secs(secs)
    }

    #[test]
    fn the_title_has_the_prefix_while_a_job_waits() {
        assert_eq!(TITLE, "FlatCraft");
        assert_eq!(WAITING_PREFIX, "Waiting: ");
        assert_eq!(ATTENTION_AFTER, Duration::from_secs(600));
        let t0 = Instant::now();
        let mut a = Attention::default();
        // Nothing waits: the window keeps its own title, nothing is sent.
        assert_eq!(a.step(&[], true, t0).title, None);
        assert_eq!(
            a.step(&[A], true, at(t0, 1)).title.as_deref(),
            Some("Waiting: FlatCraft")
        );
        assert_eq!(a.step(&[A], true, at(t0, 2)).title, None, "sent once");
        assert_eq!(
            a.step(&[], true, at(t0, 3)).title.as_deref(),
            Some("FlatCraft")
        );
        assert_eq!(a.step(&[], true, at(t0, 4)).title, None);
        assert!(!format!("{WAITING_PREFIX}{TITLE}").contains('\u{2014}'));
    }

    #[test]
    fn attention_comes_after_ten_unfocused_minutes_once() {
        let t0 = Instant::now();
        let mut a = Attention::default();
        let first = a.step(&[A], false, t0);
        assert!(!first.ask);
        assert_eq!(first.repaint_in, Some(ATTENTION_AFTER));
        let s = a.step(&[A], false, at(t0, 599));
        assert!(!s.ask);
        assert_eq!(s.repaint_in, Some(Duration::from_secs(1)));
        let s = a.step(&[A], false, at(t0, 600));
        assert!(s.ask);
        assert_eq!(s.repaint_in, None, "nothing more to wait for");
        for secs in [601, 900, 6000] {
            let s = a.step(&[A], false, at(t0, secs));
            assert!(!s.ask, "{secs} s: never again");
            assert_eq!(s.repaint_in, None);
        }
    }

    #[test]
    fn a_focused_window_is_never_asked() {
        let t0 = Instant::now();
        let mut a = Attention::default();
        for secs in [0, 600, 601, 6000] {
            let s = a.step(&[A], true, at(t0, secs));
            assert!(!s.ask, "{secs} s");
            assert_eq!(s.repaint_in, None, "{secs} s: no timer");
        }
    }

    #[test]
    fn focus_back_and_away_does_not_ask_again() {
        let t0 = Instant::now();
        let mut a = Attention::default();
        a.step(&[A], false, t0);
        assert!(a.step(&[A], false, at(t0, 600)).ask);
        a.step(&[A], true, at(t0, 700));
        assert!(!a.step(&[A], false, at(t0, 800)).ask);
        let s = a.step(&[A], false, at(t0, 1400));
        assert!(!s.ask, "the same wait asked already");
        assert_eq!(s.repaint_in, None);
    }

    #[test]
    fn the_ten_minutes_start_at_the_last_focus_loss() {
        let t0 = Instant::now();
        let mut a = Attention::default();
        // The wait starts while the window has the focus.
        a.step(&[A], true, t0);
        a.step(&[A], false, at(t0, 300));
        assert!(!a.step(&[A], false, at(t0, 600)).ask, "300 s away");
        // Back and away again: the clock starts over.
        a.step(&[A], true, at(t0, 800));
        let s = a.step(&[A], false, at(t0, 850));
        assert_eq!(s.repaint_in, Some(ATTENTION_AFTER));
        assert!(!a.step(&[A], false, at(t0, 1449)).ask);
        assert!(a.step(&[A], false, at(t0, 1450)).ask);
        // Away before the wait began: the clock starts with the wait.
        let mut b = Attention::default();
        b.step(&[], false, t0);
        b.step(&[A], false, at(t0, 500));
        assert!(!b.step(&[A], false, at(t0, 1099)).ask);
        assert!(b.step(&[A], false, at(t0, 1100)).ask);
    }

    #[test]
    fn a_new_wait_of_the_same_job_asks_again() {
        let t0 = Instant::now();
        let mut a = Attention::default();
        a.step(&[A], false, t0);
        assert!(a.step(&[A], false, at(t0, 600)).ask);
        // The job runs its first step, then waits at the next step's check.
        let next: WaitKey = (JobId(1), 1, "next");
        let s = a.step(&[], false, at(t0, 700));
        assert_eq!(s.title.as_deref(), Some("FlatCraft"));
        a.step(&[next], false, at(t0, 800));
        assert!(!a.step(&[next], false, at(t0, 1399)).ask);
        assert!(a.step(&[next], false, at(t0, 1400)).ask);
        // A wait that is gone is forgotten: the same key later is new.
        a.step(&[], false, at(t0, 1500));
        a.step(&[A], false, at(t0, 1600));
        assert!(a.step(&[A], false, at(t0, 2200)).ask);
    }

    #[test]
    fn two_waits_due_together_ask_once() {
        let t0 = Instant::now();
        let mut a = Attention::default();
        let b: WaitKey = (JobId(2), 0, "folder");
        a.step(&[A, b], false, t0);
        assert!(a.step(&[A, b], false, at(t0, 600)).ask);
        assert!(!a.step(&[A, b], false, at(t0, 601)).ask);
    }
}
