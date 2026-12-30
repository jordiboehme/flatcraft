//! Plotters over USB in the window: the poll that lists them about every
//! [`POLL_EVERY`], and the texts the Machines panel, Manage machines and
//! the start check show about them.
//!
//! The poll never blocks a frame and never lists under the session lock:
//! the finder is taken from the session (a moment under the session lock
//! and the device watch), the listing runs on a worker thread
//! ([`Polling::Worker`]), and a later frame hands the result to
//! `Session::take_device_listing` under the session lock, which never
//! clears a reset mark: only the person's click does. That call reads
//! `machines.toml` once per poll, on the frame thread: the runner (or
//! another FlatCraft) saves the reset marks in the file only, so the
//! session's copy cannot tell whether there is one to watch. It is a small
//! file, read about every two seconds. Only `main` turns polling on: a
//! window that is not told to poll never lists USB.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use flatcraft_core::document::Tool;
use flatcraft_device::link::{Found, LinkError};
use flatcraft_engine::machines::MachineId;

// ---------------------------------------------------------------- texts

/// The mark of a plotter model nobody has cut with in FlatCraft yet.
pub const UNTESTED: &str = "Untested";
/// The card of [`UNTESTED`].
pub const UNTESTED_CARD: &str = "Nobody has cut with this model in FlatCraft yet. Try a test cut first, and tell me how it went.\nIt speaks the same language as the models that are tested, so it should work.";
/// The card of [`UNTESTED`] for an HPGL cutter on USB, which never
/// answers back.
pub const UNTESTED_HPGL_CARD: &str = "Nobody has cut with this model in FlatCraft yet. Start small: cut a 100 mm line and measure it.\nFlatCraft talks to it from sample files and other people's notes, and it never answers back. Tell me on GitHub how long it was and whether the design came out turned or mirrored. Speed and force come from the cutter's panel.";

/// The card of [`UNTESTED`] beside a USB id that tested models share with
/// untested ones.
pub const UNTESTED_SOME_CARD: &str = "Nobody has cut with some of these models in FlatCraft yet. Pick yours: its card says if it is one of them.";

/// Which plotter has the mark [`UNTESTED`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Untested {
    /// A model that answers over USB.
    Answers,
    /// An HPGL cutter on USB, which never answers back.
    SendOnly,
    /// A USB id that tested models share with untested ones.
    Some,
}

/// That nobody has cut with a model, in the cards that say more than the
/// mark's own one.
pub const NOBODY: &str = "Nobody has cut with this model in FlatCraft yet.";
/// [`NOBODY`] for a USB id that several models share.
pub const NOBODY_SOME: &str = "Nobody has cut with some of these models in FlatCraft yet.";
/// The test to do with a model that answers.
pub const TEST_ANSWERS: &str = "Try a test cut first, and tell me how it went.";
/// The test to do with an HPGL cutter.
pub const TEST_SEND_ONLY: &str =
    "Start small: cut a 100 mm line, measure it and tell me on GitHub.";
/// What to do on a USB id that several models share.
pub const TEST_SOME: &str = "Pick yours: its card says if it is one of them.";
/// What else to look at after [`TEST_SEND_ONLY`].
pub const TURNED: &str = "Say too whether the design came out turned or mirrored.";
/// Where the speed and the force of an HPGL cutter come from.
pub const PANEL_SETS: &str = "Speed and force come from the cutter's panel.";

impl Untested {
    /// The mark of a model: is it a send-only cutter (HPGL over USB)?
    pub fn of(send_only: bool) -> Self {
        match send_only {
            true => Untested::SendOnly,
            false => Untested::Answers,
        }
    }

    /// The card of the mark itself.
    pub fn card(self) -> &'static str {
        match self {
            Untested::Answers => UNTESTED_CARD,
            Untested::SendOnly => UNTESTED_HPGL_CARD,
            Untested::Some => UNTESTED_SOME_CARD,
        }
    }

    /// That nobody has cut with it.
    pub fn nobody(self) -> &'static str {
        match self {
            Untested::Answers | Untested::SendOnly => NOBODY,
            Untested::Some => NOBODY_SOME,
        }
    }

    /// What to do first.
    pub fn test(self) -> &'static str {
        match self {
            Untested::Answers => TEST_ANSWERS,
            Untested::SendOnly => TEST_SEND_ONLY,
            Untested::Some => TEST_SOME,
        }
    }
}

/// The card of [`UNTESTED`] for a model ([`Untested::card`]).
pub fn untested_card(send_only: bool) -> &'static str {
    Untested::of(send_only).card()
}

/// The name of a cutter found on a USB id that several models share: its
/// id, then the maker and product strings it gave, when it gave any.
pub fn usb_printer_label(f: &Found) -> String {
    let mut label = format!("USB cutter {:04x}:{:04x}", f.vid, f.pid);
    let strings: Vec<&str> = [&f.strings.manufacturer, &f.strings.product]
        .into_iter()
        .filter_map(|s| s.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if !strings.is_empty() {
        label = format!("{label} ({})", strings.join(" "));
    }
    label
}

/// The caption over the models of a shared USB id in Add machine.
pub const PICK_MODEL: &str = "Which cutter is this?";
/// The card of [`PICK_MODEL`].
pub const PICK_MODEL_CARD: &str = "Several cutter brands use this USB id, so FlatCraft cannot tell them apart. Pick the model printed on your cutter.\nA Jinka XL Pro shows up here only when its panel's USB mode is Printer (SETUP menu). Speed and force stay on the cutter's panel.";
/// What [`PICK_MODEL_CARD`] adds for a board that calls itself
/// "CH554_CDC".
pub const CH554_LATER: &str = "This board (CH554_CDC) needs a USB setup that FlatCraft learns in a later version. Pick a model only if you want to try.";
/// The rest of the card then, with the line break before it: what
/// [`PICK_MODEL_CARD`] says, shorter.
pub const CH554_PICK: &str = "\nSeveral cutter brands use this USB id: pick the model printed on your cutter. A Jinka XL Pro shows up only when its panel's USB mode is Printer. Speed and force stay on the cutter's panel.";
/// What the card of the Skycut model adds in Add machine.
pub const SKYCUT_WIDER: &str = "C24 and D24 cut wider: make a copy and widen the roll.";
/// Why a Silhouette plotter of a model FlatCraft does not know cannot be
/// added.
pub const UNKNOWN_WHY: &str =
    "FlatCraft does not know this model yet. Report it with the link below.";

/// The name of a Silhouette plotter of a model FlatCraft does not know.
pub fn unknown_model(vid: u16, pid: u16) -> String {
    format!("Unknown Silhouette ({vid:04x}:{pid:04x})")
}

/// The line under a Silhouette plotter of a model FlatCraft does not know:
/// its id, to report it.
pub fn unknown_report(vid: u16, pid: u16) -> String {
    format!("Tell me about it with its id {vid:04x}:{pid:04x}, so a later FlatCraft can learn it.")
}

/// The link under [`unknown_report`] that opens the plotter form of the
/// issue tracker ([`report_url`]).
pub const REPORT_MODEL: &str = "Report this model";
/// The card of [`REPORT_MODEL`].
pub const REPORT_MODEL_CARD: &str = "Opens the plotter form of FlatCraft's issue tracker on GitHub in your browser, with this plotter's id filled in.\nAdd the model name printed on the plotter and send it. You need a free GitHub account. With the id, a later FlatCraft can learn to talk to this model.";

/// The plotter form of the issue tracker with the USB id `vid:pid` filled
/// in (the field id of `.github/ISSUE_TEMPLATE/plotter_support.yml`).
pub fn report_url(vid: u16, pid: u16) -> String {
    format!(
        "{}&usb={}",
        super::help::PLOTTER_URL,
        super::help::encode(&format!("{vid:04x}:{pid:04x}"))
    )
}

/// The card of a plotter found on USB, to add it as a machine.
pub fn add_card(name: &str) -> String {
    let name = super::groups::kept(name);
    format!(
        "Adds the plotter plugged in now as a machine called {name}.\nIts jobs go to this plotter only. You can rename it."
    )
}

/// [`add_card`] with what its mark `untested` says: that nobody has cut with
/// the model stands in the short part, the test to do in the rest. `more`
/// stands at the end, in place of where speed and force come from: there is
/// no room for both.
pub fn add_card_with(name: &str, untested: Option<Untested>, more: &str) -> String {
    use super::groups::{parts, with_more};
    let mut text = add_card(name);
    if let Some(u) = untested {
        let (short, rest) = parts(&text);
        let rest = rest.unwrap_or_default();
        text = format!("{short}\n{rest} {}", u.test());
        text = super::groups::with_note(&text, &format!(" {}", u.nobody()));
    }
    match (more, untested) {
        ("", Some(Untested::SendOnly)) => with_more(&text, PANEL_SETS),
        ("", _) => text,
        (more, _) => with_more(&text, more),
    }
}

/// [`PICK_MODEL_CARD`]; with a board FlatCraft cannot set up yet (`ch554`)
/// it says so first.
pub fn pick_model_card(ch554: bool) -> String {
    if ch554 {
        format!("{CH554_LATER}{CH554_PICK}")
    } else {
        PICK_MODEL_CARD.into()
    }
}

/// Why a plotter found on USB is not offered: a machine of the list is
/// that plotter already.
pub fn already_added(name: &str) -> String {
    format!("This plotter is in your list already, as {name}.")
}

/// Why a plotter without a serial number is not offered: a machine of its
/// model without a serial is in the list already, and FlatCraft cannot
/// tell two such plotters apart.
pub fn same_model_added(name: &str) -> String {
    format!(
        "Your machine {name} is this model already. This plotter has no serial number, so FlatCraft cannot tell it from another one of its kind. Use {name} for it, and connect only one of them at a time."
    )
}

/// The card of [`flatcraft_engine::jobs::usb::SEVERAL`] in the Machines
/// panel.
pub const SEVERAL_CARD: &str = "More than one plotter of this model is plugged in. Pick the one that is this machine in Machines, under Plotter.\nFlatCraft does not know which one it is. Plotters without a serial number cannot be told apart: connect only one of them at a time.";

/// The dimmed entry of "Plotter over USB" while no plotter is found.
pub const NO_PLOTTER_FOUND: &str = "No plotter found";
/// The card of [`NO_PLOTTER_FOUND`], under what to do
/// ([`not_connected_here`]).
pub const NO_PLOTTER_DESC: &str = "The plotters that are plugged in and switched on show up here, so you can add one.\nA Jinka XL Pro shows up only when its panel's USB mode is set to Printer.";

/// What to do when FlatCraft sees no plotter on USB. On Linux it adds the
/// udev rule that lets a signed-in person use the plotter.
pub fn not_connected_card(linux: bool) -> String {
    let mut text = String::from(
        "FlatCraft does not see this plotter on USB right now. Plug the plotter in and switch it on.\nFlatCraft looks every two seconds, and the dot turns green once it is there.",
    );
    if linux {
        text.push_str(&format!(
            " On Linux, a plotter can be out of reach until a udev rule lets you use it. Put these lines into {}:\n{}\nThen run \"sudo udevadm control --reload-rules\". Then plug the plotter in again.",
            flatcraft_device::link::UDEV_RULES_FILE,
            flatcraft_device::link::udev_rule()
        ));
    }
    text
}

/// [`not_connected_card`] for this computer.
pub fn not_connected_here() -> String {
    not_connected_card(cfg!(target_os = "linux"))
}

/// The card of a plotter that is connected.
pub const CONNECTED_CARD: &str = "The plotter is plugged in and switched on, and FlatCraft sees it on USB. A job sent now goes down the cable.";
/// The card of a plotter that is connected and carries a mark (a switch
/// off and on, or Eject): the next job waits for it.
pub const CONNECTED_MARKED_CARD: &str = "The plotter is plugged in and switched on, and FlatCraft sees it on USB.\nBefore the next job goes down the cable, do what the line below asks.";

/// The button that clears the reset mark of a plotter. Only the person's
/// click clears a mark: FlatCraft cannot tell a switch off and on from a
/// re-plug of the cable.
pub const RESET_BUTTON: &str = "I turned it off and on again";
/// The card of [`RESET_BUTTON`], with a nod to the help desk classic.
pub const RESET_HINT: &str = "Tells FlatCraft that you switched the plotter off and on. Pulling the cable out and in is not enough.\nHave you tried turning it off and on again? A write that broke off can leave half a command in the plotter, and switching it off empties it. A pulled cable does not: the plotter keeps its own power.";
/// A click on [`RESET_BUTTON`] from a frame drawn before a job of the
/// machine started: the job holds the plotter, nothing is reset.
pub const RESET_BUSY: &str =
    "A job is going to this plotter right now, so FlatCraft leaves it alone.";
/// The card of a plotter that another FlatCraft process sends to.
pub const SENDING_ELSEWHERE_CARD: &str = "Another FlatCraft window, or the FlatCraft an agent runs, is running a job on this plotter right now.\nThis window leaves the plotter alone until that job ends. Like two DJs on one deck: one at a time.";

/// A click on [`RESET_BUTTON`] while another FlatCraft window or an agent
/// sends to the plotter: the mark is that job's own guard, nothing changes.
pub const RESET_ELSEWHERE: &str = "Another FlatCraft window or an agent is sending to this plotter right now, so FlatCraft leaves its mark alone.";

/// The line of a machine with a reset mark whose plotter FlatCraft saw go
/// away and come back. That may be a switch off and on, or only a re-plug
/// of the cable or a sleep and wake: they look the same, so the mark stays
/// and the line points at [`RESET_BUTTON`] below it.
pub const BACK_AGAIN: &str =
    "FlatCraft saw the plotter go away and come back. If you switched it off and on, say so below.";

/// The line the Stop question adds for a plotter over USB.
pub const STOP_PLOTTER: &str = "The plotter goes on until its buffer is empty, maybe the whole job. Only its touchscreen or its power switch stops it.";

/// The line of a machine with an Eject mark: a job was cancelled or
/// stopped before its end, so the head is not at home.
pub const EJECT_TEXT: &str =
    "Press Eject on the plotter, then load the mat again. Or switch it off and on.";
/// The button that clears the Eject mark of a plotter. Only the person's
/// click clears it.
pub const EJECT_BUTTON: &str = "I pressed Eject";
/// The card of [`EJECT_BUTTON`].
pub const EJECT_HINT: &str = "Tells FlatCraft that the head is home again. Press Eject on the plotter and load the mat again before you click this.\nThe last job was cancelled or stopped, so the head stands where it ended. Eject sends it home and lets the mat out. Switching the plotter off and on works too. Like Marty McFly: back to the start.";
/// The line of a machine with the Eject mark "end not seen".
pub const END_NOT_SEEN_TEXT: &str =
    "FlatCraft did not see the end of the last job here. Is it done?";
/// The button that clears the Eject mark "end not seen".
pub const END_SEEN_BUTTON: &str = "It is done";
/// The card of [`END_SEEN_BUTTON`].
pub const END_SEEN_HINT: &str = "Tells FlatCraft that the plotter has stopped. If you cancelled the job on it, press Eject first and load the mat again.\nFlatCraft could not ask the plotter whether it finished, so it asks you.";
/// A click on [`EJECT_BUTTON`] or [`END_SEEN_BUTTON`] that could not be
/// stored.
pub const EJECT_NOT_STORED: &str =
    "FlatCraft could not store that, so it still asks before the next job";

/// Every text of this module and of the USB parts of the window, for the
/// tests of the wording.
pub fn texts() -> Vec<String> {
    vec![
        UNTESTED.into(),
        UNTESTED_CARD.into(),
        UNTESTED_HPGL_CARD.into(),
        UNTESTED_SOME_CARD.into(),
        usb_printer_label(&Found {
            strings: flatcraft_device::link::UsbStrings {
                manufacturer: Some("XILI".into()),
                product: Some("STM32 USB DEVICE".into()),
            },
            vid: 0x0483,
            pid: 0x5750,
            serial: None,
            port: String::new(),
        }),
        PICK_MODEL.into(),
        PICK_MODEL_CARD.into(),
        CH554_LATER.into(),
        CH554_PICK.into(),
        NOBODY.into(),
        NOBODY_SOME.into(),
        TEST_ANSWERS.into(),
        TEST_SEND_ONLY.into(),
        TEST_SOME.into(),
        PANEL_SETS.into(),
        TURNED.into(),
        SKYCUT_WIDER.into(),
        NO_PLOTTER_DESC.into(),
        super::cut_bar::HPGL_USB_CARD.into(),
        super::cut_bar::USB_NO_FORCE.into(),
        super::cut_bar::USB_NO_SPEED.into(),
        super::cut_bar::USB_NO_SPEED_YET.into(),
        super::cut_bar::usb_speed_sent(20),
        super::inspector::pattern::LADDER_HPGL_USB_LINE.into(),
        super::profiles_window::HPGL_FILE_ONLY.into(),
        super::profiles_window::SPEED_UNKNOWN.into(),
        flatcraft_device::store::HPGL_USB_IDS_ONLY.into(),
        super::profiles_window::HPGL_USB_IDS_FIXED.into(),
        UNKNOWN_WHY.into(),
        unknown_model(0x0b4d, 0x1234),
        unknown_report(0x0b4d, 0x1234),
        REPORT_MODEL.into(),
        REPORT_MODEL_CARD.into(),
        add_card("Silhouette Cameo 2"),
        already_added("Cameo"),
        same_model_added("Cameo"),
        SEVERAL_CARD.into(),
        super::manage_machines::PLOTTER_HINT.into(),
        super::manage_machines::ANY_PLOTTER.into(),
        super::manage_machines::PLOTTER_BUSY.into(),
        super::manage_machines::PLOTTER_MARKED.into(),
        NO_PLOTTER_FOUND.into(),
        NO_PLOTTER_DESC.into(),
        not_connected_card(true),
        not_connected_card(false),
        CONNECTED_CARD.into(),
        RESET_BUTTON.into(),
        RESET_HINT.into(),
        RESET_BUSY.into(),
        RESET_ELSEWHERE.into(),
        SENDING_ELSEWHERE_CARD.into(),
        BACK_AGAIN.into(),
        STOP_PLOTTER.into(),
        CONNECTED_MARKED_CARD.into(),
        EJECT_TEXT.into(),
        EJECT_BUTTON.into(),
        EJECT_HINT.into(),
        END_NOT_SEEN_TEXT.into(),
        END_SEEN_BUTTON.into(),
        END_SEEN_HINT.into(),
        EJECT_NOT_STORED.into(),
        super::machines_panel::SENT_ALL.into(),
        super::machines_panel::sent_line(0.45),
        super::machines_panel::time_left(None, 0.0),
        super::machines_panel::time_left(Some(Tool::Blade), 30.0),
        super::machines_panel::time_left(Some(Tool::Pen), 200.0),
        super::machines_panel::time_left(Some(Tool::Blade), 7.0 * 3600.0),
        super::machines_panel::time_left(Some(Tool::Blade), 28_200.0),
        super::machines_panel::PAUSED_ON_PLOTTER.into(),
        super::machines_panel::WATCH_CARD.into(),
        super::machines_panel::STOP_USB_HINT.into(),
        super::jobs::CANCELLED_AT_PLOTTER.into(),
        super::jobs::cancelled_card(0),
        super::jobs::cancelled_card(1),
        super::jobs::cancelled_card(3),
        super::QUIT_WATCH_LINE.into(),
        super::QUIT_WATCH_HINT.into(),
        super::quit_watch_jobs_line(2),
        super::QUIT_STOPPING_WATCH.into(),
        super::machines_panel::SENT_STEP_ALL.into(),
        super::machines_panel::sent_of_step(0, 2, 1.0),
        flatcraft_engine::cutlog::CANCELLED_NOT_RATED.into(),
        flatcraft_engine::jobs::check::END_NOT_SEEN.into(),
        flatcraft_engine::jobs::check::EJECT_FIRST.into(),
        flatcraft_engine::jobs::check::READY_HEAD_LEFT_PLAIN.into(),
        super::machines_panel::PAUSE_HINT.into(),
        super::machines_panel::connected(None),
        super::machines_panel::connected(Some("2 days ago")),
        super::manage_machines::USB_WHY.into(),
        super::debug::device_status(Some(&flatcraft_device::TransportSpec::Usb {
            vid: 0x0b4d,
            pid: 0x112b,
        }))
        .into(),
        flatcraft_engine::jobs::usb::NEEDS_RESET.into(),
        flatcraft_engine::jobs::usb::SENDING_ELSEWHERE.into(),
        flatcraft_engine::jobs::check::READY_HEAD_LEFT.into(),
        flatcraft_engine::jobs::check::READY_AT_ORIGIN.into(),
        flatcraft_engine::jobs::check::READY_AT_ORIGIN_ROLL.into(),
        flatcraft_engine::jobs::check::STAY_ON.into(),
        flatcraft_engine::jobs::usb::NOT_CONNECTED.into(),
        flatcraft_engine::jobs::usb::SEVERAL.into(),
        flatcraft_engine::jobs::runner::PAUSE_WAITS.into(),
    ]
}

// ---------------------------------------------------------------- polling

/// How often the window lists the plotters on USB.
pub const POLL_EVERY: Duration = Duration::from_secs(2);

/// How often the window asks the lock files whether another FlatCraft
/// sends to a marked machine ([`DevicePoll::elsewhere`]).
pub const ELSEWHERE_EVERY: Duration = Duration::from_millis(500);

/// Whether and how the window lists the plotters on USB.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Polling {
    /// Never (the default: tests and the screenshots, unless they ask).
    #[default]
    Off,
    /// On a worker thread, one listing at a time (`main`).
    Worker,
    /// On the frame thread, so a poll lands in the frame that asked for it
    /// (tests, with a fake finder only).
    Inline,
}

/// The window's state of the USB poll.
#[derive(Debug, Default)]
pub struct DevicePoll {
    pub mode: Polling,
    /// When the last listing started, by the window's clock.
    pub(crate) last: Option<Instant>,
    /// The listing that runs on the worker thread.
    pub(crate) pending: Option<Receiver<Result<Vec<Found>, LinkError>>>,
    /// List at the next frame (the person went to Machines).
    pub(crate) soon: bool,
    /// Machines showed at the last frame.
    manage_open: bool,
    /// The machines with a mark (reset or Eject) whose job is being sent
    /// now (`JobRunner::sending_on`): the mark is the job's own, so no
    /// view shows it (`machines_panel::shown_mark`).
    pub sending: HashSet<MachineId>,
    /// The machines with a mark (reset or Eject) whose job another
    /// FlatCraft process (a second window, or the server an agent runs)
    /// is sending now: it holds their sending lock
    /// (`flatcraft_engine::locks`). The mark is that job's own, so no view
    /// offers to clear it.
    pub elsewhere: HashSet<MachineId>,
    /// When [`DevicePoll::elsewhere`] was asked last, by the window's
    /// clock, and for which marked machines: it is asked again after
    /// [`ELSEWHERE_EVERY`], or at once when those machines change.
    elsewhere_asked: Option<(Instant, Vec<MachineId>)>,
}

impl DevicePoll {
    /// Whether a listing is due at `now`.
    pub(crate) fn due(&self, now: Instant) -> bool {
        self.mode != Polling::Off
            && self.pending.is_none()
            && (self.soon
                || self
                    .last
                    .is_none_or(|t| now.saturating_duration_since(t) >= POLL_EVERY))
    }

    /// The finished listing of the worker, if any. A worker that died
    /// gives nothing, and the next poll starts a new one.
    pub(crate) fn finished(&mut self) -> Option<Result<Vec<Found>, LinkError>> {
        let rx = self.pending.as_ref()?;
        match rx.try_recv() {
            Ok(listing) => {
                self.pending = None;
                Some(listing)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.pending = None;
                None
            }
        }
    }
}

// ---------------------------------------------------------------- app

impl super::FlatCraftApp {
    /// Runs the USB poll: takes a finished listing, starts the next one
    /// when it is due, and notes which marked machines a job holds now.
    /// Never call it while holding the session lock.
    pub(crate) fn pump_devices(&mut self, ctx: &egui::Context) {
        // A job that is being sent has a mark of its own: no reset is
        // shown for it. The runner is asked with the session lock released.
        let (runner, marked, dir) = {
            let s = super::lock(&self.session);
            let marked: Vec<MachineId> = s
                .machines
                .list
                .iter()
                .filter(|m| m.has_mark())
                .map(|m| m.id.clone())
                .collect();
            (std::sync::Arc::clone(&s.jobs), marked, s.config_dir.clone())
        };
        let (sending, others): (HashSet<MachineId>, Vec<MachineId>) = {
            let (a, b): (Vec<MachineId>, Vec<MachineId>) =
                marked.into_iter().partition(|id| runner.sending_on(id));
            (a.into_iter().collect(), b)
        };
        self.devices.sending = sending;
        // A job of another process holds the machine's sending lock. Asked
        // with no lock held, and not at every frame: it opens a small file
        // per marked machine.
        let now = (self.clock)();
        let due = match &self.devices.elsewhere_asked {
            Some((at, of)) => {
                *of != others || now.saturating_duration_since(*at) >= ELSEWHERE_EVERY
            }
            None => true,
        };
        if due {
            self.devices.elsewhere = flatcraft_engine::locks::sending_elsewhere_of(&dir, &others);
            self.devices.elsewhere_asked = Some((now, others));
        }
        // While a machine is marked, its lock file is asked again soon: a
        // job another window starts (or ends) shows within that time, not
        // only at the next poll.
        if self
            .devices
            .elsewhere_asked
            .as_ref()
            .is_some_and(|(_, of)| !of.is_empty())
        {
            ctx.request_repaint_after(ELSEWHERE_EVERY);
        }
        // Machines lists what is plugged in now.
        let manage = self.ui.workspace == super::Workspace::Machines;
        if manage && !self.devices.manage_open {
            self.devices.soon = true;
        }
        self.devices.manage_open = manage;
        if let Some(listing) = self.devices.finished() {
            self.take_listing(listing);
        }
        let now = (self.clock)();
        if self.devices.due(now) {
            self.devices.last = Some(now);
            self.devices.soon = false;
            // A moment under the session lock and the watch (lock order:
            // session, watch); the listing itself runs without either.
            let finder = {
                let s = super::lock(&self.session);
                flatcraft_engine::devices::lock(&s.devices).finder()
            };
            match self.devices.mode {
                Polling::Inline => {
                    let listing = finder.try_find();
                    self.take_listing(listing);
                }
                Polling::Worker => {
                    let (tx, rx) = std::sync::mpsc::channel();
                    let repaint = ctx.clone();
                    let started = std::thread::Builder::new()
                        .name("flatcraft-usb-list".into())
                        .spawn(move || {
                            let _ = tx.send(finder.try_find());
                            repaint.request_repaint();
                        });
                    // A thread that cannot start: the next poll tries again.
                    if started.is_ok() {
                        self.devices.pending = Some(rx);
                    }
                }
                Polling::Off => {}
            }
        }
        if self.devices.mode != Polling::Off {
            ctx.request_repaint_after(POLL_EVERY);
        }
    }

    /// Hands a listing to the session, which follows the reset marks
    /// (it never clears one).
    fn take_listing(&mut self, listing: Result<Vec<Found>, LinkError>) {
        super::lock(&self.session).take_device_listing(listing);
    }

    /// "I pressed Eject" or "It is done": clears the Eject mark of machine
    /// `id`, in the file and in the session. The power-cycle mark stays,
    /// and so does the watch for a switch off and on. The person's click
    /// only, never an agent's (an agent confirms Eject through the start
    /// check, when allowed). A mark that could not be cleared in the file
    /// stays shown.
    ///
    /// Nothing changes while a job of the machine is being sent, here or
    /// by another FlatCraft process: the mark is then the job's own (its
    /// watch saves "end not seen" before it watches). The guards are
    /// those of [`Self::clear_reset_mark`], asked inside the write.
    pub fn clear_eject_mark(&mut self, id: &MachineId) {
        self.clear_mark(id, false);
    }

    /// "I turned it off and on again": clears the reset mark of machine `id`
    /// and its Eject mark (a power cycle also homes the head), in the file
    /// and in the session, and stops watching its plotter. The
    /// person's click only, never an agent's. A mark that could not be
    /// cleared in the file stays shown.
    ///
    /// Nothing changes while a job of the machine is being sent: the mark
    /// is then the job's own. The button is not shown then, but a click
    /// can come from a frame drawn just before the job started. So
    /// `sending_on` is asked inside the write, under the lock every write
    /// of `machines.toml` takes (`Machines::update`). A job is shown as
    /// sending before it saves its mark, and it saves the mark through
    /// that same lock. So either the job's mark is written after this
    /// clear, or the job is sending when the clear looks, and the clear
    /// leaves it. (Lock order: session, the machines write, the runner.
    /// The runner never holds its own lock while it writes the machines.)
    pub fn clear_reset_mark(&mut self, id: &MachineId) {
        self.clear_mark(id, true);
    }

    /// Clears the Eject mark of machine `id`, and with `reset` its reset
    /// mark too (and stops watching its plotter), unless a job of the
    /// machine is being sent ([`Self::clear_reset_mark`]).
    fn clear_mark(&mut self, id: &MachineId, reset: bool) {
        let (busy, failed, runner) = {
            let mut s = super::lock(&self.session);
            let dir = s.config_dir.clone();
            let runner = std::sync::Arc::clone(&s.jobs);
            let mut busy = None;
            // Another FlatCraft process takes the machine's sending lock
            // before it saves its mark, and saves it under the machines
            // file lock this write holds: so it is asked here too.
            let (fresh, written) =
                flatcraft_engine::machines::Machines::update(&dir, &s.machines, |all| {
                    if runner.sending_on(id) {
                        busy = Some(RESET_BUSY);
                    } else if flatcraft_engine::locks::sending_elsewhere(&dir, id) {
                        busy = Some(RESET_ELSEWHERE);
                    } else if let Some(m) = all.list.iter_mut().find(|m| &m.id == id) {
                        // A power cycle also sends the head home: the
                        // Eject mark goes too (`Machines::clear_reset`).
                        if reset {
                            m.needs_reset = false;
                        }
                        m.eject = None;
                    }
                });
            match written {
                Ok(()) => {
                    s.take_machines(fresh);
                    if busy.is_none() && reset {
                        flatcraft_engine::devices::lock(&s.devices).unwatch(id);
                    }
                    (busy, None, runner)
                }
                Err(e) => {
                    // As saved: a clear that was not written is not done.
                    if let Ok(now) = flatcraft_engine::machines::Machines::read(&dir) {
                        s.take_machines(now);
                    }
                    (busy, Some(e.to_string()), runner)
                }
            }
        };
        if let Some(why) = busy {
            self.toast(super::Toast::info(why));
            return;
        }
        // The person's word also counts for an end this process did not
        // see: the next start check does not ask it again.
        if failed.is_none() {
            runner.end_confirmed_by_person(id);
        }
        if let Some(e) = failed {
            let text = if reset {
                format!(
                    "FlatCraft could not store that the plotter was switched off and on, so it still waits for a reset: {e}"
                )
            } else {
                format!("{EJECT_NOT_STORED}: {e}")
            };
            self.toast(super::Toast::error(text));
        }
    }
}

/// The system presets of the USB device `vid:pid`
/// (`flatcraft_device::presets::presets_for`), remembered: the presets
/// are built in, and the lists that ask are drawn every frame. Two or
/// more for a USB id that several models share: the person picks one.
pub(crate) fn presets_of(vid: u16, pid: u16) -> &'static [&'static str] {
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock, PoisonError};
    type Memo = Mutex<HashMap<(u16, u16), &'static [&'static str]>>;
    static MEMO: OnceLock<Memo> = OnceLock::new();
    // One small list per USB id ever seen, kept for the whole run.
    MEMO.get_or_init(Memo::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry((vid, pid))
        .or_insert_with(|| {
            Box::leak(flatcraft_device::presets::presets_for(vid, pid).into_boxed_slice())
        })
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};

    use flatcraft_device::link::{Finder, Found, Link, LinkError};

    use super::Polling;
    use crate::ui::{FlatCraftApp, lock};

    /// A fake bus whose listing waits until the test lets it go, as a slow
    /// USB listing would.
    struct SlowBus {
        go: Mutex<Receiver<()>>,
        started: Mutex<Sender<()>>,
    }

    fn cameo() -> Found {
        Found {
            strings: Default::default(),
            vid: 0x0b4d,
            pid: 0x112b,
            serial: Some("SLOW".into()),
            port: "usb-slow".into(),
        }
    }

    impl Finder for SlowBus {
        fn find(&self) -> Vec<Found> {
            self.started.lock().unwrap().send(()).unwrap();
            self.go.lock().unwrap().recv().unwrap();
            vec![cameo()]
        }

        fn open(&self, _: &Found) -> Result<Box<dyn Link>, LinkError> {
            Err(LinkError::NothingSent(
                "a listing test opens nothing".into(),
            ))
        }
    }

    #[test]
    fn presets_of_lists_every_model_of_a_shared_id() {
        use super::presets_of;
        assert_eq!(
            presets_of(0x0483, 0x5750),
            [
                "jinka-xl-pro-721",
                "jinka-xl-pro-1351",
                "skycut-makercraft",
                "vevor-eh-720ts",
                "vevor-sk-720t"
            ]
        );
        assert_eq!(presets_of(0x7447, 0x5419), ["uscutter-mh-mk2"]);
        assert_eq!(presets_of(0x0b4d, 0x112b), ["silhouette-cameo-2"]);
        assert!(presets_of(0x0b4d, 0x11ff).is_empty());
        // Remembered: the same list each time.
        assert!(std::ptr::eq(
            presets_of(0x0483, 0x5750),
            presets_of(0x0483, 0x5750)
        ));
    }

    #[test]
    fn usb_printer_label_names_the_strings_it_has() {
        use super::usb_printer_label;
        let with = |manufacturer: Option<&str>, product: Option<&str>| Found {
            strings: flatcraft_device::link::UsbStrings {
                manufacturer: manufacturer.map(str::to_string),
                product: product.map(str::to_string),
            },
            vid: 0x0483,
            pid: 0x5750,
            serial: None,
            port: "p".into(),
        };
        assert_eq!(
            usb_printer_label(&with(Some("XILI"), Some("STM32 USB DEVICE"))),
            "USB cutter 0483:5750 (XILI STM32 USB DEVICE)"
        );
        assert_eq!(
            usb_printer_label(&with(None, Some("CH554_CDC"))),
            "USB cutter 0483:5750 (CH554_CDC)"
        );
        assert_eq!(
            usb_printer_label(&with(Some("GigaDevice"), None)),
            "USB cutter 0483:5750 (GigaDevice)"
        );
        assert_eq!(usb_printer_label(&with(None, None)), "USB cutter 0483:5750");
        assert_eq!(
            usb_printer_label(&with(Some(" "), Some(""))),
            "USB cutter 0483:5750"
        );
    }

    #[test]
    fn untested_card_follows_send_only() {
        use super::{UNTESTED_CARD, UNTESTED_HPGL_CARD, untested_card};
        assert_eq!(untested_card(false), UNTESTED_CARD);
        assert_eq!(untested_card(true), UNTESTED_HPGL_CARD);
        assert!(UNTESTED_HPGL_CARD.contains("100 mm"));
    }

    #[test]
    fn the_worker_lists_without_holding_up_a_frame() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
        flatcraft_engine::machines::Machines::seeded(None)
            .save(dir.path())
            .unwrap();
        let (go, go_rx) = channel();
        let (started_tx, started) = channel();
        let bus = SlowBus {
            go: Mutex::new(go_rx),
            started: Mutex::new(started_tx),
        };
        let session = Arc::new(Mutex::new(flatcraft_engine::session::Session::with_finder(
            profiles,
            flatcraft_engine::prefs::Preferences::default(),
            true,
            dir.path().into(),
            Arc::new(bus),
        )));
        let ctx = egui::Context::default();
        let mut app = FlatCraftApp::new(&ctx, session.clone(), dir.path().into())
            .with_device_polling(Polling::Worker);
        // The frame starts the listing and goes on while it waits.
        app.pump_devices(&ctx);
        started.recv().unwrap();
        assert!(app.devices.pending.is_some());
        // The session is free meanwhile, and nothing was taken yet.
        let found = |s: &flatcraft_mcp::SharedSession| {
            flatcraft_engine::devices::lock(&lock(s).devices)
                .found()
                .to_vec()
        };
        assert!(found(&session).is_empty());
        // Frames go on; no second listing starts while one runs.
        app.pump_devices(&ctx);
        app.pump_devices(&ctx);
        assert!(started.try_recv().is_err());
        go.send(()).unwrap();
        let start = std::time::Instant::now();
        while found(&session).is_empty() {
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::sleep(std::time::Duration::from_millis(5));
            app.pump_devices(&ctx);
        }
        assert_eq!(found(&session), vec![cameo()]);
        assert!(app.devices.pending.is_none());
    }
}
