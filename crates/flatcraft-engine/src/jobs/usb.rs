//! Sending a job to a plotter over USB: the plotter of the machine is
//! picked from a fresh listing, the reset mark is checked and then saved
//! before the first byte, and the end of the job decides whether the mark
//! goes again. One connection is held for the whole job, across its steps
//! (the runner keeps the transport); it closes at the end, after a stop or
//! after a failure.
//!
//! The mark says "the plotter may hold part of a job": while it is set
//! nothing is sent to that plotter, not even a status question. It is
//! cleared only when the connection closes after every step ended cleanly
//! (or the plotter refused before anything of a step went out), when the plotter was seen away and back
//! ([`crate::session::Session::poll_devices`]), or by the person in the
//! window.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::link::{Found, LinkError};
use flatcraft_device::{
    MachineTransport, PlotterProfile, RunControl, SendReport, Transport, TransportError,
    TransportSpec,
};

use super::runner::{DeviceTransports, MACHINE_GONE, OutputFolder, TransportFactory};
use crate::devices::{DeviceWatch, PlotterPick, lock};
use crate::machines::{Machine, MachineId, Machines};

/// A USB send to a machine whose plotter needs a reset.
pub const NEEDS_RESET: &str = "This plotter needs a reset: a job was stopped or broke off. Turn the plotter off and on, then try again.";

/// A USB send while no plotter of the machine is connected.
/// The start of the failure when `machines.toml` is there but cannot be
/// read: the reset mark could be in it, so nothing is sent (fail closed).
pub const MACHINES_UNREADABLE: &str =
    "FlatCraft cannot read its machines file, so nothing was sent.";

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
}

impl PlotterTransports {
    pub fn new(devices: Arc<Mutex<DeviceWatch>>, config_dir: PathBuf) -> Self {
        Self {
            devices,
            config_dir,
        }
    }

    /// The machine `id` as saved now, so a mark or a serial set since the
    /// job started counts. A file that cannot be read refuses the send.
    fn machine_now(&self, id: &MachineId) -> Result<Machine, TransportError> {
        let all = Machines::read(&self.config_dir).map_err(|e| {
            // The parser's first line names the file and the place.
            let why = e.lines().next().unwrap_or_default().trim_end_matches('.');
            TransportError::Refused(format!(
                "{MACHINES_UNREADABLE} {why}. Fix the file, then send again."
            ))
        })?;
        all.get(id)
            .cloned()
            .ok_or_else(|| TransportError::Refused(MACHINE_GONE.into()))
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
    /// refuse on the mark, open the link, save the mark, hand the link on.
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
        if m.needs_reset {
            return Err(TransportError::Refused(NEEDS_RESET.into()));
        }
        let finder = lock(&self.devices).finder();
        let link = match finder.open(&found) {
            Ok(link) => link,
            // Nothing reached the plotter: a plain refusal, no mark.
            Err(e @ (LinkError::Busy(_) | LinkError::Denied(_) | LinkError::NothingSent(_))) => {
                return Err(TransportError::Refused(e.to_string()));
            }
            // The open may have sent part of a status question (the
            // Windows probe, R22): the plotter needs a reset.
            Err(e) => {
                if let Err(why) = keep_mark(&self.devices, &self.config_dir, &m, profile, &found) {
                    eprintln!("warning: cannot save that the plotter needs a reset: {why}");
                }
                return Err(TransportError::NeedsReset(sentence(&e.to_string())));
            }
        };
        // The mark is on disk before the first byte, so a crash or a kill
        // while sending leaves it set. Without it nothing is sent.
        if let Err(why) = save_mark(&self.config_dir, &m.id, true) {
            return Err(TransportError::Refused(format!(
                "FlatCraft could not save that a job is going to the plotter, so nothing was sent: {why}."
            )));
        }
        Ok(Box::new(UsbSend {
            inner: Some(MachineTransport::new(link)),
            clean: true,
            devices: Arc::clone(&self.devices),
            config_dir: self.config_dir.clone(),
            machine: m,
            profile: profile.clone(),
            found,
        }))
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
        match profile.transport {
            TransportSpec::Usb { .. } => self
                .machine_now(machine)
                .ok()
                .filter(|m| m.profile_id == profile.id)
                .is_some_and(|m| self.pick(&m, profile).is_ok()),
            _ => DeviceTransports.connected(machine, profile),
        }
    }
}

/// A send over an open link: [`MachineTransport`], then step 6 of the
/// module docs. A clean end, or a refusal before anything of the job went
/// out, clears the mark; a stop and a failure keep it and watch the plotter
/// for a switch off and on.
/// The connection to the plotter for one job: every step is sent through
/// it, and dropping it closes the link and settles the mark.
struct UsbSend {
    /// `None` once closed.
    inner: Option<MachineTransport>,
    /// Every step so far ended cleanly or was refused before anything of it
    /// went out. False from the start of a send until it ends, so a crash in
    /// the middle keeps the mark.
    clean: bool,
    devices: Arc<Mutex<DeviceWatch>>,
    config_dir: PathBuf,
    machine: Machine,
    profile: PlotterProfile,
    found: Found,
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
        self.clean = false;
        let sent = inner.send_job(job, name, log, ctl);
        match &sent {
            // The driver says no reset is needed (R15).
            Ok(_) | Err(TransportError::Refused(_)) => self.clean = true,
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
