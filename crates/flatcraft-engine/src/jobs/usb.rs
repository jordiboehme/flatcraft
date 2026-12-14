//! Sending a job to a plotter over USB: the plotter of the machine is
//! picked from a fresh listing, the reset mark is checked and then saved
//! before the first byte, and the end of the job decides whether the mark
//! goes again. One connection is held for the whole job, across its steps
//! (the runner keeps the transport); it closes at the end, after a stop or
//! after a failure.
//!
//! The mark says "the plotter may hold part of a job": while it is set
//! nothing is sent to that plotter, not even a status question, also not
//! from another machine that reaches the same plotter. It is cleared only
//! when the connection closes after every step ended cleanly (or the
//! plotter refused before anything of a step went out), or by the person
//! in the window ("I turned it off and on again"). A plotter seen away and
//! back never clears it: a re-plug looks the same as a switch off and on.
//! Each step after the first saves it again before its first byte, in case
//! it was cleared between the steps.
//!
//! A stop before any byte of the job left (also one asked while the link
//! is being opened, or before the answer to the pre-send question) ends
//! the job as a plain stop: the driver says no reset is needed, so the
//! mark saved before the open goes again, as after a clean end. An open
//! that may have sent part of its probe and failed keeps the mark (R22).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::link::{Found, LinkError};
use flatcraft_device::{
    MachineTransport, PlotterProfile, ProfileStore, RunControl, SendReport, Transport,
    TransportError, TransportSpec,
};

use super::runner::{DeviceTransports, MACHINE_GONE, OutputFolder, PlotterState, TransportFactory};
use crate::devices::{DeviceWatch, PlotterPick, lock};
use crate::locks::{self, SendingLock};
use crate::machines::{Machine, MachineId, Machines};

/// A USB send to a machine whose plotter needs a reset.
pub const NEEDS_RESET: &str = "This plotter needs a reset: a job was stopped or broke off. Switch the plotter off and on, then click \"I turned it off and on again\" in the FlatCraft window.";

/// A USB send to a plotter that another machine, `name`, marked as needing
/// a reset. That machine may never be watched (its preset is gone, or it
/// has no serial while two plotters are connected), so the text also says
/// how to get rid of it.
pub fn needs_reset_of(name: &str) -> String {
    format!(
        "\"{name}\" on this plotter needs a reset: a job there was stopped or broke off. Switch the plotter off and on, then click \"I turned it off and on again\" for {name} in the FlatCraft window. If that machine is gone, remove it in Manage machines."
    )
}

/// The start of the failure when `machines.toml` is there but cannot be
/// read: the reset mark could be in it, so nothing is sent (fail closed).
pub const MACHINES_UNREADABLE: &str =
    "FlatCraft cannot read its machines file, so nothing was sent.";

/// A USB send, the start check and the Machines panel while another
/// FlatCraft process (a second window, or the server an agent runs) is
/// sending to this plotter: its reset mark is that job's own.
pub const SENDING_ELSEWHERE: &str = "Another FlatCraft window or an agent is sending to this plotter right now. Wait until that job ends, then try again.";

/// A USB send when the machine's sending lock cannot be made or locked:
/// the send fails closed, since the lock guards the reset mark.
pub const SENDING_LOCK_FAILED: &str = "FlatCraft could not lock a file in its settings folder, so nothing was sent. The drive of that folder may not support file locks. Copy the settings folder to a folder on a drive of this computer. Then start FlatCraft with FLATCRAFT_CONFIG_DIR set to that folder. If that does not help, tell us in an issue.";

/// A USB send to a plotter that another job of this FlatCraft holds open.
pub const PLOTTER_IN_USE: &str =
    "Another job is using this plotter. Wait for it to end, then try again.";

/// A USB send while no plotter of the machine is connected.
pub const NOT_CONNECTED: &str = "The plotter is not connected. Plug it in and switch it on.";

/// A USB send to a machine without a saved serial while several plotters
/// of its model are connected.
pub const SEVERAL: &str =
    "More than one plotter of this kind is connected. Pick yours in Manage machines.";

/// The text of a plotter that could not be picked.
fn pick_text(p: PlotterPick) -> &'static str {
    match p {
        // A saved serial whose plotter is not there: the plotter of this
        // machine is not connected, whatever else is.
        PlotterPick::NotConnected | PlotterPick::WrongSerial => NOT_CONNECTED,
        PlotterPick::SeveralConnected => SEVERAL,
    }
}

/// The transports of a session: File Output and the test machine as
/// [`DeviceTransports`] opens them, and USB plotters through the session's
/// device watch, with the reset mark in the machines file of `config_dir`.
pub struct PlotterTransports {
    devices: Arc<Mutex<DeviceWatch>>,
    config_dir: PathBuf,
    /// Where the user presets are, so the profiles of the other machines
    /// are read as saved now.
    profiles_dir: PathBuf,
}

impl PlotterTransports {
    pub fn new(
        devices: Arc<Mutex<DeviceWatch>>,
        config_dir: PathBuf,
        profiles_dir: PathBuf,
    ) -> Self {
        Self {
            devices,
            config_dir,
            profiles_dir,
        }
    }

    /// The machines as saved now. A file that cannot be read refuses the
    /// send.
    fn machines_now(&self) -> Result<Machines, TransportError> {
        Machines::read(&self.config_dir).map_err(|e| {
            // The parser's first line names the file and the place.
            let why = e.lines().next().unwrap_or_default().trim_end_matches('.');
            TransportError::Refused(format!(
                "{MACHINES_UNREADABLE} {why}. Fix the file, then send again."
            ))
        })
    }

    /// The machine `id` as saved now, so a mark or a serial set since the
    /// job started counts. A file that cannot be read refuses the send.
    fn machine_now(&self, id: &MachineId) -> Result<Machine, TransportError> {
        self.machines_now()?
            .get(id)
            .cloned()
            .ok_or_else(|| TransportError::Refused(MACHINE_GONE.into()))
    }

    /// Another machine of `all` whose mark may stand in the way of a send
    /// to the plotter `found`: the mark guards the plotter, not only its
    /// machine. A machine whose job another FlatCraft process is sending
    /// counts as [`Blocked::SendingElsewhere`]; one whose job this process
    /// sends holds a plotter of its own ([`Hold`] refuses the same one).
    fn marked_by_another(&self, all: &Machines, m: &Machine, found: &Found) -> Option<Blocked> {
        let others: Vec<&Machine> = all
            .list
            .iter()
            .filter(|o| o.id != m.id && o.needs_reset)
            .filter(|o| !locks::sending_here(&self.config_dir, &o.id))
            .collect();
        if others.is_empty() {
            return None;
        }
        // A store that cannot be read knows no profile: every plotter may
        // be theirs. The store is read and the profiles resolved before
        // the watch is taken, which is then held for work in memory only.
        let store = ProfileStore::load(&self.profiles_dir).ok();
        let profiles: Vec<Option<PlotterProfile>> = others
            .iter()
            .map(|o| store.as_ref().and_then(|s| s.plotter(&o.profile_id).ok()))
            .collect();
        let reaching: Vec<&Machine> = {
            let watch = lock(&self.devices);
            others
                .iter()
                .zip(&profiles)
                .filter(|(o, profile)| watch.may_be_plotter_of(o, profile.as_ref(), found))
                .map(|(o, _)| *o)
                .collect()
        };
        // The lock files are asked with the watch let go.
        let first = reaching.first()?;
        Some(
            match reaching
                .iter()
                .any(|o| locks::sending_elsewhere(&self.config_dir, &o.id))
            {
                true => Blocked::SendingElsewhere,
                false => Blocked::MarkedBy(first.name.clone()),
            },
        )
    }

    /// Lists the plotters now (without holding the watch) and picks the
    /// one of `m`. A listing that fails picks nothing: a stale list could
    /// name a plotter that is gone.
    fn pick(&self, m: &Machine, profile: &PlotterProfile) -> Result<Found, &'static str> {
        let finder = lock(&self.devices).finder();
        let listing = finder.try_find();
        let mut watch = lock(&self.devices);
        if !watch.take_listing(listing) {
            return Err(NOT_CONNECTED);
        }
        watch.plotter_for(m, profile).map_err(pick_text)
    }

    /// Steps 1 to 5 of a USB send (see the module docs): pick the plotter,
    /// hold it for this job, take the machine's sending lock, refuse on a
    /// mark (of this machine or of another that reaches the same plotter),
    /// open the link and save the mark (before the open when the open
    /// writes, else after it), hand the link on.
    fn open_usb(
        &self,
        machine: &MachineId,
        profile: &PlotterProfile,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        let m = self.machine_now(machine)?;
        // The plotter picking reads the model from the profile the machine
        // names: never one of another machine.
        if m.profile_id != profile.id {
            return Err(TransportError::Refused(format!(
                "The machine '{}' now uses another plotter preset than this job, so nothing was sent. Send the job again.",
                m.name
            )));
        }
        let found = self
            .pick(&m, profile)
            .map_err(|t| TransportError::Refused(t.into()))?;
        // One job at a time on a plotter, whichever machine reaches it.
        let hold = Hold::take(&self.devices, &found)
            .ok_or_else(|| TransportError::Refused(PLOTTER_IN_USE.into()))?;
        // One process at a time on a machine: held from before the mark is
        // saved until it is settled, so another FlatCraft process never
        // takes this job's own mark for a reset to ask for.
        let sending = match SendingLock::take(&self.config_dir, &m.id) {
            Ok(Some(l)) => l,
            Ok(None) => return Err(TransportError::Refused(SENDING_ELSEWHERE.into())),
            // Fail closed: the lock guards the reset mark.
            Err(e) => {
                return Err(TransportError::Refused(format!(
                    "{SENDING_LOCK_FAILED} ({})",
                    plain(&e.to_string())
                )));
            }
        };
        // Read again under the lock: a job of another process may have
        // ended meanwhile. A mark of this machine is now nobody's job: a
        // reset to ask for.
        let all = self.machines_now()?;
        let m = all
            .get(machine)
            .cloned()
            .ok_or_else(|| TransportError::Refused(MACHINE_GONE.into()))?;
        if m.needs_reset {
            return Err(TransportError::Refused(NEEDS_RESET.into()));
        }
        if let Some(b) = self.marked_by_another(&all, &m, &found) {
            return Err(TransportError::Refused(b.text()));
        }
        let finder = lock(&self.devices).finder();
        // An open that writes (the Windows probe, R22) may leave part of a
        // status question in the plotter: the mark goes on disk first.
        let writes = finder.open_writes();
        if writes && let Err(why) = save_mark(&self.config_dir, &m.id, true) {
            return Err(TransportError::Refused(not_marked(&why)));
        }
        let link = match finder.open(&found) {
            Ok(link) => link,
            // An open that writes nothing sent nothing (nusb): a plain
            // refusal, also when the plotter went away meanwhile.
            Err(e) if !writes => return Err(TransportError::Refused(e.to_string())),
            // Nothing reached the plotter: a plain refusal, the mark goes.
            Err(e @ (LinkError::Busy(_) | LinkError::Denied(_) | LinkError::NothingSent(_))) => {
                if let Err(why) = save_mark(&self.config_dir, &m.id, false) {
                    eprintln!("warning: cannot clear the reset mark: {why}");
                }
                return Err(TransportError::Refused(e.to_string()));
            }
            // The probe may have gone out in part: the plotter needs a
            // reset.
            Err(e) => {
                if let Err(why) = keep_mark(&self.devices, &self.config_dir, &m, profile, &found) {
                    eprintln!("warning: cannot save that the plotter needs a reset: {why}");
                }
                return Err(TransportError::NeedsReset(sentence(&e.to_string())));
            }
        };
        // The mark is on disk before the first byte, so a crash or a kill
        // while sending leaves it set. Without it nothing is sent.
        if !writes && let Err(why) = save_mark(&self.config_dir, &m.id, true) {
            return Err(TransportError::Refused(not_marked(&why)));
        }
        Ok(Box::new(UsbSend {
            inner: Some(MachineTransport::new(link)),
            clean: true,
            sent_steps: 0,
            devices: Arc::clone(&self.devices),
            config_dir: self.config_dir.clone(),
            machine: m,
            profile: profile.clone(),
            found,
            _sending: sending,
            _hold: hold,
        }))
    }
}

/// What stands in the way of a USB job on a plotter with a reset mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blocked {
    /// The machine's plotter needs a reset ([`NEEDS_RESET`]).
    NeedsReset,
    /// Another machine, by name, that reaches the same plotter needs a
    /// reset ([`needs_reset_of`]).
    MarkedBy(String),
    /// Another FlatCraft process is sending to it ([`SENDING_ELSEWHERE`]).
    SendingElsewhere,
}

impl Blocked {
    /// The text of a refusal, with what to do.
    pub fn text(&self) -> String {
        match self {
            Self::NeedsReset => NEEDS_RESET.into(),
            Self::MarkedBy(name) => needs_reset_of(name),
            Self::SendingElsewhere => SENDING_ELSEWHERE.into(),
        }
    }
}

/// What the reset mark of machine `m` means now: nothing without a mark,
/// [`Blocked::SendingElsewhere`] while another FlatCraft process holds the
/// machine's sending lock, else [`Blocked::NeedsReset`]. While a job of
/// this process holds the lock (between its steps too) the mark is that
/// job's own: nothing.
pub fn mark_state(config_dir: &Path, m: &Machine) -> Option<Blocked> {
    if !m.needs_reset || locks::sending_here(config_dir, &m.id) {
        return None;
    }
    Some(if locks::sending_elsewhere(config_dir, &m.id) {
        Blocked::SendingElsewhere
    } else {
        Blocked::NeedsReset
    })
}

/// A system text without its last period, to sit inside a sentence.
fn plain(text: &str) -> &str {
    text.trim().trim_end_matches('.')
}

/// The refusal when the mark could not be saved before a step.
fn not_marked(why: &str) -> String {
    format!(
        "FlatCraft could not save that a job is going to the plotter, so nothing was sent: {}.",
        why.trim_end_matches('.')
    )
}

/// A plotter held by one job ([`DeviceWatch::hold`]), let go when this is
/// dropped: at the end of the job, after a stop, a failure or a panic.
struct Hold {
    devices: Arc<Mutex<DeviceWatch>>,
    found: Found,
}

impl Hold {
    fn take(devices: &Arc<Mutex<DeviceWatch>>, found: &Found) -> Option<Self> {
        lock(devices).hold(found).then(|| Self {
            devices: Arc::clone(devices),
            found: found.clone(),
        })
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        lock(&self.devices).release(&self.found);
    }
}

/// `text` as a sentence that ends with exactly one period.
fn sentence(text: &str) -> String {
    let t = text.trim();
    if t.ends_with(['.', '!', '?']) {
        t.to_string()
    } else {
        format!("{t}.")
    }
}

/// Saves the reset mark of `m` and watches its plotter `found` for a switch
/// off and on. Returns the error of the save; the watch starts either way.
fn keep_mark(
    devices: &Mutex<DeviceWatch>,
    config_dir: &Path,
    m: &Machine,
    profile: &PlotterProfile,
    found: &Found,
) -> Result<(), String> {
    let saved = save_mark(config_dir, &m.id, true);
    lock(devices).watch_plotter(m, profile, found);
    saved
}

/// Sets (`on`) or clears the reset mark of machine `id` in the machines file
/// and checks that the file holds it now.
fn save_mark(config_dir: &Path, id: &MachineId, on: bool) -> Result<(), String> {
    let mut all = Machines::read(config_dir)?;
    let written = if on {
        all.mark_needs_reset(config_dir, id)
    } else {
        all.clear_reset(config_dir, id)
    };
    written.map_err(|e| e.to_string())?;
    match Machines::read(config_dir)?.get(id) {
        Some(m) if m.needs_reset == on => Ok(()),
        Some(_) => Err("the machines file did not keep the change".into()),
        None => Err(MACHINE_GONE.into()),
    }
}

impl TransportFactory for PlotterTransports {
    fn open(
        &self,
        machine: &Machine,
        profile: &PlotterProfile,
        folder: Option<OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        match profile.transport {
            TransportSpec::Usb { .. } => self.open_usb(&machine.id, profile),
            _ => DeviceTransports.open(machine, profile, folder, estimate_s),
        }
    }

    fn connected(&self, machine: &MachineId, profile: &PlotterProfile) -> bool {
        self.plotter_state(machine, profile).connected
    }

    /// For a USB machine: whether its plotter is there, what mark stands
    /// in the way (of this machine, or of another machine that reaches the
    /// same plotter), and whether the finder's links may be send-only.
    fn plotter_state(&self, machine: &MachineId, profile: &PlotterProfile) -> PlotterState {
        if !matches!(profile.transport, TransportSpec::Usb { .. }) {
            return PlotterState {
                connected: DeviceTransports.connected(machine, profile),
                ..PlotterState::default()
            };
        }
        let may_be_send_only = lock(&self.devices).finder().may_be_send_only();
        let Ok(all) = self.machines_now() else {
            return PlotterState {
                may_be_send_only,
                ..PlotterState::default()
            };
        };
        let Some(m) = all.get(machine).filter(|m| m.profile_id == profile.id) else {
            return PlotterState {
                may_be_send_only,
                ..PlotterState::default()
            };
        };
        let found = self.pick(m, profile).ok();
        let blocked = mark_state(&self.config_dir, m).or_else(|| {
            found
                .as_ref()
                .and_then(|f| self.marked_by_another(&all, m, f))
        });
        PlotterState {
            connected: found.is_some(),
            blocked: blocked.map(|b| b.text()),
            may_be_send_only,
        }
    }
}

/// The connection to the plotter for one job: every step is sent through
/// it (step 6 of the module docs), and dropping it closes the link, settles
/// the mark and lets go of the plotter.
struct UsbSend {
    /// `None` once closed.
    inner: Option<MachineTransport>,
    /// Every step so far ended cleanly or was refused before anything of it
    /// went out. False from the start of a send until it ends, so a crash in
    /// the middle keeps the mark.
    clean: bool,
    /// The steps sent through it so far.
    sent_steps: usize,
    devices: Arc<Mutex<DeviceWatch>>,
    config_dir: PathBuf,
    machine: Machine,
    profile: PlotterProfile,
    found: Found,
    /// The machine's sending lock, let go once the link is closed and the
    /// mark settled. Fields drop in this order: the lock goes before the
    /// plotter's [`Hold`]. While this process holds the lock,
    /// `marked_by_another` skips this machine's mark (it is the job's own),
    /// so a job of another machine on the same plotter must still meet the
    /// Hold then, and gets `PLOTTER_IN_USE`.
    _sending: SendingLock,
    /// Let go last.
    _hold: Hold,
}

impl Transport for UsbSend {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        name: &str,
        log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        let Some(inner) = self.inner.as_mut() else {
            return Err(TransportError::Io(
                "internal: the connection to the plotter is closed.".into(),
            ));
        };
        if !self.clean {
            // A step before may have left part of a job in the plotter:
            // nothing more goes out on this connection.
            return Err(TransportError::NeedsReset(NEEDS_RESET.into()));
        }
        // The mark may have been cleared while the job waited between its
        // steps: it is on disk again before this step's first byte.
        if self.sent_steps > 0
            && let Err(why) = save_mark(&self.config_dir, &self.machine.id, true)
        {
            return Err(TransportError::Refused(not_marked(&why)));
        }
        self.sent_steps += 1;
        self.clean = false;
        let sent = inner.send_job(job, name, log, ctl);
        match &sent {
            // The driver says no reset is needed (R15): also a stop before
            // anything of the job left (Jordi, 2026-12-14).
            Ok(_) | Err(TransportError::Refused(_) | TransportError::StoppedNothingSent) => {
                self.clean = true;
            }
            // A stop, a failure, and anything else: the plotter may hold
            // part of the job. The mark is saved again, in case anything
            // cleared it while the job ran.
            Err(_) => {
                let (m, p, f) = (&self.machine, &self.profile, &self.found);
                if let Err(why) = keep_mark(&self.devices, &self.config_dir, m, p, f) {
                    eprintln!("warning: cannot save that the plotter needs a reset: {why}");
                }
            }
        }
        sent
    }
}

impl Drop for UsbSend {
    /// Closes the link, then clears the mark when every step ended cleanly.
    fn drop(&mut self) {
        drop(self.inner.take());
        if !self.clean {
            return;
        }
        match save_mark(&self.config_dir, &self.machine.id, false) {
            Ok(()) => lock(&self.devices).unwatch(&self.machine.id),
            // The mark stays: the next send asks for a reset, the safe side.
            Err(why) => eprintln!("warning: cannot clear the reset mark: {why}"),
        }
    }
}
