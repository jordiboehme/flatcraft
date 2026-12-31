//! Sending a job to a plotter over USB: the plotter of the machine is
//! picked from a fresh listing, the marks are checked, the reset mark is
//! saved before the first byte, and the end of each step decides which
//! mark stays ([`step_marks`]). One connection is held for the whole job,
//! across its steps (the runner keeps the transport); it closes at the
//! end, after a stop or after a failure.
//!
//! The reset mark (`needs_reset`, "switch it off and on") says "the
//! plotter may hold part of a write": while it is set nothing is sent to
//! that plotter, not even a status question, also not from another
//! machine that reaches the same plotter. Once the write with `H` went
//! out whole (the transport reports `watching`), it is downgraded to the
//! Eject mark "end not seen" at once, so a crash during the watch leaves
//! that. The end of the step then saves the Eject mark it calls for (a
//! cancel on the plotter, a stop before `H`), or none after a confirmed
//! end. The reset mark is cleared when the connection closes after no
//! step needed a power cycle (an Eject mark stays until the person
//! confirms it), or by the person in the window ("I turned it off and on
//! again"). A plotter seen away and back never clears it: a re-plug looks
//! the same as a switch off and on. Each step after the first saves it
//! again before its first byte, in case it was cleared between the steps.
//!
//! A stop before any byte of the job left (also one asked while the link
//! is being opened, or before the answer to the pre-send question) ends
//! the job as a plain stop: the driver says no reset is needed, so the
//! mark saved before the open goes again, as after a clean end. An open
//! that may have sent part of its probe and failed keeps the mark (R22).
//!
//! A send-only cutter (an HPGL cutter over USB, `driving-hpgl.md`) never
//! gets an Eject mark: it is never asked anything, so nothing is
//! downgraded. Its reset mark stays after a stop or a failure once job
//! bytes went out, and goes after a whole job, a stop before any byte or a
//! refusal ([`step_marks`]).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::driver::EndWatch;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::link::{Found, LinkError};
use flatcraft_device::{
    Checkpoint, MachineTransport, PlotterProfile, ProfileStore, Protocol, RunControl, SendReport,
    Transport, TransportError, TransportSpec,
};

use super::check::EJECT_FIRST;
use super::runner::{DeviceTransports, MACHINE_GONE, OutputFolder, PlotterState, TransportFactory};
use crate::devices::{DeviceWatch, PlotterPick, lock};
use crate::locks::{self, SendingLock};
use crate::machines::{EjectReason, Machine, MachineId, Machines, MarkKind};

/// A USB send to a machine whose plotter needs a reset.
pub const NEEDS_RESET: &str = "This plotter needs a reset: a write to it broke off, so it may hold half a command. Switch the plotter off and on, then click \"I turned it off and on again\" in the FlatCraft window.";

/// A USB send to a plotter that another machine, `name`, marked as needing
/// a reset. That machine may never be watched (its preset is gone, or it
/// has no serial while two plotters are connected), so the text also says
/// how to get rid of it.
pub fn needs_reset_of(name: &str) -> String {
    format!(
        "\"{name}\" on this plotter needs a reset: a write to it broke off, so it may hold half a command. Switch the plotter off and on, then click \"I turned it off and on again\" for {name} in the FlatCraft window. If that machine is gone, remove it in Machines."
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
pub const SENDING_LOCK_FAILED: &str = "FlatCraft could not lock a file in its settings folder, so nothing was sent. The drive of that folder may not support file locks. Copy the settings folder to a folder on a drive of this computer. Then start FlatCraft with FLATCRAFT_CONFIG_DIR set to that folder. If that does not help, tell me in an issue.";

/// A USB send to a plotter that another job of this FlatCraft holds open.
pub const PLOTTER_IN_USE: &str = "Another job is using this plotter, and the plotter may still be cutting it. Wait for that job to end, then try again.";

/// A USB send while no plotter of the machine is connected.
pub const NOT_CONNECTED: &str = "The plotter is not connected. Plug it in and switch it on.";

/// A USB send to a machine without a saved serial while several plotters
/// of its model are connected.
pub const SEVERAL: &str =
    "More than one plotter of this kind is connected. Pick yours in Machines.";

/// A USB send to the machine `name`, which moved to a preset with another
/// id since the job was made.
pub fn other_preset(name: &str) -> String {
    format!(
        "The machine '{name}' now uses another plotter preset than this job, so nothing was sent. Send the job again."
    )
}

/// The text of a plotter that could not be picked.
fn pick_text(p: PlotterPick) -> &'static str {
    match p {
        // A saved serial whose plotter is not there: the plotter of this
        // machine is not connected, whatever else is.
        PlotterPick::NotConnected | PlotterPick::WrongSerial => NOT_CONNECTED,
        PlotterPick::SeveralConnected => SEVERAL,
    }
}

/// Lets time pass for the waits of a USB send (the watch after `H`).
/// Tests hand in one that returns at once ([`crate::session::Session::set_usb_sleep`]).
pub type Sleep = Arc<dyn Fn(Duration) + Send + Sync>;

/// The sleep of a real send.
pub fn real_sleep() -> Sleep {
    Arc::new(std::thread::sleep)
}

/// The Eject marks that stand in the way of a USB job: the strongest
/// reason of them, and every machine that carries one (the machine of the
/// job, and others that may reach the same plotter).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EjectAsk {
    /// `CancelledAtPlotter` or `StoppedBeforeHome` over `EndNotSeen`.
    pub reason: EjectReason,
    /// The machines whose Eject mark the person confirms with this ask.
    pub machines: Vec<MachineId>,
}

/// The transports of a session: File Output and the test machine as
/// [`DeviceTransports`] opens them, and USB plotters through the session's
/// device watch, with the marks in the machines file of `config_dir`.
pub struct PlotterTransports {
    devices: Arc<Mutex<DeviceWatch>>,
    config_dir: PathBuf,
    /// Where the user presets are, so the profiles of the other machines
    /// are read as saved now.
    profiles_dir: PathBuf,
    /// The sleep every USB transport hands its waits to, as set now.
    sleep: Arc<Mutex<Sleep>>,
}

impl PlotterTransports {
    pub fn new(
        devices: Arc<Mutex<DeviceWatch>>,
        config_dir: PathBuf,
        profiles_dir: PathBuf,
        sleep: Arc<Mutex<Sleep>>,
    ) -> Self {
        Self {
            devices,
            config_dir,
            profiles_dir,
            sleep,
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
        let reaching = self.others_reaching(all, m, found, |o| o.needs_reset);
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

    /// The machines of `all` other than `m` that `wanted` picks, whose job
    /// this process does not send, and that may reach the plotter `found`.
    fn others_reaching<'a>(
        &self,
        all: &'a Machines,
        m: &Machine,
        found: &Found,
        wanted: impl Fn(&Machine) -> bool,
    ) -> Vec<&'a Machine> {
        let others: Vec<&Machine> = all
            .list
            .iter()
            .filter(|o| o.id != m.id && wanted(o))
            .filter(|o| !locks::sending_here(&self.config_dir, &o.id))
            .collect();
        if others.is_empty() {
            return others;
        }
        // A store that cannot be read knows no profile: every plotter may
        // be theirs. The store is read and the profiles resolved before
        // the watch is taken, which is then held for work in memory only.
        let store = ProfileStore::load(&self.profiles_dir).ok();
        let profiles: Vec<Option<PlotterProfile>> = others
            .iter()
            .map(|o| store.as_ref().and_then(|s| s.plotter(&o.profile_id).ok()))
            .collect();
        let watch = lock(&self.devices);
        others
            .iter()
            .zip(&profiles)
            .filter(|(o, profile)| watch.may_be_plotter_of(o, profile.as_ref(), found))
            .map(|(o, _)| *o)
            .collect()
    }

    /// The Eject marks in the way of a job of `m` (of `all`) on the plotter
    /// `found` (`None`: not connected, so only `m`'s own): `m`'s and those
    /// of other machines that may reach the same plotter. Machines whose
    /// job this process sends are skipped: their mark is that job's own.
    /// A reset mark wins over an Eject mark ([`Machine::mark`]).
    fn eject_ask(&self, all: &Machines, m: &Machine, found: Option<&Found>) -> Option<EjectAsk> {
        fn reason(m: &Machine) -> Option<EjectReason> {
            match m.mark() {
                Some(MarkKind::Eject(r)) => Some(r),
                _ => None,
            }
        }
        let mut marked: Vec<&Machine> = Vec::new();
        if reason(m).is_some() && !locks::sending_here(&self.config_dir, &m.id) {
            marked.push(m);
        }
        if let Some(f) = found {
            marked.extend(self.others_reaching(all, m, f, |o| reason(o).is_some()));
        }
        let reasons: Vec<EjectReason> = marked.iter().filter_map(|o| reason(o)).collect();
        let strongest = reasons
            .iter()
            .copied()
            .find(|r| *r != EjectReason::EndNotSeen)
            .or_else(|| reasons.first().copied())?;
        Some(EjectAsk {
            reason: strongest,
            machines: marked.iter().map(|o| o.id.clone()).collect(),
        })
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
            return Err(TransportError::Refused(other_preset(&m.name)));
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
        // The start check clears it once the person confirms: only a send
        // that skipped the check meets it here.
        if m.eject.is_some() {
            return Err(TransportError::Refused(EJECT_FIRST.into()));
        }
        if let Some(b) = self.marked_by_another(&all, &m, &found) {
            return Err(TransportError::Refused(b.text()));
        }
        let finder = lock(&self.devices).finder();
        // An open that writes (the Windows probe of R22, for a Silhouette
        // only) may leave part of a status question in the plotter: the
        // mark goes on disk first.
        let writes = finder.open_writes(&found);
        if writes && let Err(why) = save_marks(&self.config_dir, &m.id, true, EjectChange::Keep) {
            return Err(TransportError::Refused(not_marked(&why)));
        }
        let link = match finder.open(&found) {
            Ok(link) => link,
            // An open that writes nothing sent nothing (nusb): a plain
            // refusal, also when the plotter went away meanwhile.
            Err(e) if !writes => return Err(TransportError::Refused(e.to_string())),
            // Nothing reached the plotter: a plain refusal, the mark goes.
            Err(e @ (LinkError::Busy(_) | LinkError::Denied(_) | LinkError::NothingSent(_))) => {
                if let Err(why) = save_marks(&self.config_dir, &m.id, false, EjectChange::Keep) {
                    say_on_stderr!("warning: cannot clear the reset mark: {why}");
                }
                return Err(TransportError::Refused(e.to_string()));
            }
            // The probe may have gone out in part: the plotter needs a
            // reset.
            Err(e) => {
                if let Err(why) = keep_mark(&self.devices, &self.config_dir, &m, profile, &found) {
                    say_on_stderr!("warning: cannot save that the plotter needs a reset: {why}");
                }
                return Err(TransportError::NeedsReset(sentence(&e.to_string())));
            }
        };
        // The mark is on disk before the first byte, so a crash or a kill
        // while sending leaves it set. Without it nothing is sent.
        if !writes && let Err(why) = save_marks(&self.config_dir, &m.id, true, EjectChange::Keep) {
            return Err(TransportError::Refused(not_marked(&why)));
        }
        // Each wait asks the sleep set now, and lets go of it before it
        // sleeps.
        let sleep = Arc::clone(&self.sleep);
        let sleeper = move |d: Duration| {
            let f = Arc::clone(&sleep.lock().unwrap_or_else(PoisonError::into_inner));
            f(d);
        };
        let mut transport = MachineTransport::with_sleeper(link, Box::new(sleeper));
        // An HPGL machine: the pacing is the one of `profile`, the profile
        // the job was frozen with, as the profile store loaded and checked
        // it (`ProfileStore::plotter`). Never a value built elsewhere.
        if let Protocol::Hpgl { pacing, .. } = profile.protocol {
            transport = transport.with_hpgl(pacing);
        }
        Ok(Box::new(UsbSend {
            inner: Some(transport),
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

/// Saves the reset mark of `m` (its Eject mark stays as it is) and watches
/// its plotter `found` for a switch off and on. Returns the error of the
/// save; the watch starts either way.
fn keep_mark(
    devices: &Mutex<DeviceWatch>,
    config_dir: &Path,
    m: &Machine,
    profile: &PlotterProfile,
    found: &Found,
) -> Result<(), String> {
    let saved = save_marks(config_dir, &m.id, true, EjectChange::Keep);
    lock(devices).watch_plotter(m, profile, found);
    saved
}

/// What a save does to the Eject mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EjectChange {
    /// It stays as saved now.
    Keep,
    /// It becomes this (`None`: no Eject mark).
    Set(Option<EjectReason>),
}

/// Saves the marks of machine `id` in the machines file, in one write
/// (`needs_reset`, and the Eject mark as `eject` says), and checks that
/// the file holds them now.
fn save_marks(
    config_dir: &Path,
    id: &MachineId,
    needs_reset: bool,
    eject: EjectChange,
) -> Result<(), String> {
    let mut all = Machines::read(config_dir)?;
    let written = match eject {
        EjectChange::Keep => all.set_needs_reset(config_dir, id, needs_reset),
        EjectChange::Set(e) => all.set_marks(config_dir, id, needs_reset, e),
    };
    written.map_err(|e| e.to_string())?;
    match Machines::read(config_dir)?.get(id) {
        Some(m)
            if m.needs_reset == needs_reset
                && (eject == EjectChange::Keep || eject == EjectChange::Set(m.eject)) =>
        {
            Ok(())
        }
        Some(_) => Err("the machines file did not keep the change".into()),
        None => Err(MACHINE_GONE.into()),
    }
}

/// The marks a USB step leaves when it ended with `sent`; `watched` says
/// whether the transport reported `watching` (the write with `H` went out
/// whole), when the reset mark was already downgraded to "end not seen".
/// Returns `needs_reset` and what becomes of the Eject mark. A `true`
/// keeps the power-cycle mark and watches the plotter.
///
/// One table for every USB dialect, kept in this one place (the rows of
/// the 0.3.0 design, Part 1): a cancel on the plotter and a stop or a
/// failure before `H` with every write whole leave an Eject mark; an end
/// that was not confirmed leaves "end not seen"; a confirmed end leaves
/// no mark; a refusal before anything went out leaves the Eject mark as
/// it was; anything else may have left part of a write in the plotter.
///
/// The one exception is a send-only cutter (`send_only`, an HPGL cutter
/// over USB, `driving-hpgl.md` section 5): it never gets an Eject mark.
/// Every row then keeps no Eject mark, and the power-cycle mark stays after
/// every end but `Ok`, `StoppedNothingSent` and `Refused`. Its driver never
/// reports `watching` and its loop never ends with `CancelledAtPlotter`,
/// `StoppedBeforeHome` or `NeedsEject`; should one come, it keeps the
/// power-cycle mark (the safe side).
fn step_marks(
    sent: &Result<SendReport, TransportError>,
    watched: bool,
    send_only: bool,
) -> (bool, EjectChange) {
    if send_only {
        let needs_reset = !matches!(
            sent,
            Ok(_) | Err(TransportError::StoppedNothingSent | TransportError::Refused(_))
        );
        return (needs_reset, EjectChange::Set(None));
    }
    // Every row below holds whether the watch ran or not: an unconfirmed
    // end saves "end not seen" again also after the downgrade, and a send
    // that never watched (a send-only link) saves it here first.
    let _ = watched;
    match sent {
        Ok(report) if report.end_confirmed => (false, EjectChange::Set(None)),
        Ok(_) => (false, EjectChange::Set(Some(EjectReason::EndNotSeen))),
        Err(TransportError::CancelledAtPlotter) => (
            false,
            EjectChange::Set(Some(EjectReason::CancelledAtPlotter)),
        ),
        Err(TransportError::StoppedBeforeHome | TransportError::NeedsEject(_)) => (
            false,
            EjectChange::Set(Some(EjectReason::StoppedBeforeHome)),
        ),
        // The driver says no reset is needed (R15): also a stop before
        // anything of the job left (Jordi, 2026-12-14).
        Err(TransportError::StoppedNothingSent | TransportError::Refused(_)) => {
            (false, EjectChange::Keep)
        }
        // A stop, a failure, and anything else: the plotter may hold part
        // of a write.
        Err(_) => (true, EjectChange::Keep),
    }
}

/// The control of one USB step: it passes everything on, and the first
/// time the transport reports `watching` it downgrades the reset mark to
/// the Eject mark "end not seen" before it passes that on too.
struct WatchMarks<'a> {
    inner: &'a mut dyn RunControl,
    config_dir: &'a Path,
    machine: &'a MachineId,
    /// `watching` was reported in this step.
    watched: bool,
    /// A send-only cutter: never downgraded to an Eject mark.
    send_only: bool,
}

impl RunControl for WatchMarks<'_> {
    fn progress(&mut self, done: f64) {
        self.inner.progress(done);
    }

    fn checkpoint(&mut self) -> Checkpoint {
        self.inner.checkpoint()
    }

    fn begins(&mut self) {
        self.inner.begins();
    }

    fn watching(&mut self, w: EndWatch) {
        // A send-only cutter never gets an Eject mark: its power-cycle
        // mark stays until the step ends ([`step_marks`]).
        if !self.watched && !self.send_only {
            let end_not_seen = EjectChange::Set(Some(EjectReason::EndNotSeen));
            // A failed save keeps the power-cycle mark: the safe side.
            if let Err(why) = save_marks(self.config_dir, self.machine, false, end_not_seen) {
                say_on_stderr!(
                    "warning: cannot save that the whole job reached the plotter: {why}"
                );
            }
        }
        self.watched = true;
        self.inner.watching(w);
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

    /// Clears the Eject marks of `machines` in one write of the machines
    /// file; their reset marks stay. Refused while another FlatCraft
    /// process sends to one of them: the mark is that job's own.
    fn confirm_eject(&self, machines: &[MachineId]) -> Result<(), String> {
        let all = self.machines_now().map_err(|e| e.to_string())?;
        let mut busy = false;
        // Asked inside the write: the other process takes the sending lock
        // before it saves its mark, and saves it under the same file lock.
        let (_, written) = Machines::update(&self.config_dir, &all, |all| {
            busy = machines
                .iter()
                .any(|id| locks::sending_elsewhere(&self.config_dir, id));
            if busy {
                return;
            }
            for m in all.list.iter_mut().filter(|m| machines.contains(&m.id)) {
                m.eject = None;
            }
        });
        if busy {
            return Err(SENDING_ELSEWHERE.into());
        }
        written.map_err(|e| e.to_string())
    }

    /// The Eject mark of `machine` as `machines.toml` holds it now.
    fn eject_mark(&self, machine: &MachineId) -> Option<EjectReason> {
        Machines::read(&self.config_dir).ok()?.get(machine)?.eject
    }

    /// The preset `machines.toml` names for `machine`, lined up with its zero,
    /// from the files as they are now: another process may have saved any.
    fn profile_now(&self, machine: &MachineId) -> Option<PlotterProfile> {
        let machines = Machines::read(&self.config_dir).ok()?;
        let m = machines.get(machine)?;
        let store = ProfileStore::load(&self.profiles_dir).ok()?;
        crate::machines::lined_up_on(&store, &m.profile_id, Some(m)).ok()
    }

    /// For a USB machine: whether its plotter is there, what mark stands
    /// in the way (of this machine, or of another machine that reaches the
    /// same plotter), whether the finder's links may be send-only, and
    /// the Eject marks the start check asks for.
    fn plotter_state(&self, machine: &MachineId, profile: &PlotterProfile) -> PlotterState {
        let send_only = profile.is_send_only();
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
                send_only,
                ..PlotterState::default()
            };
        };
        let Some(m) = all.get(machine).filter(|m| m.profile_id == profile.id) else {
            return PlotterState {
                may_be_send_only,
                send_only,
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
            send_only,
            eject: self.eject_ask(&all, m, found.as_ref()),
        }
    }
}

/// The connection to the plotter for one job: every step is sent through
/// it (step 6 of the module docs), and dropping it closes the link, settles
/// the mark and lets go of the plotter.
struct UsbSend {
    /// `None` once closed.
    inner: Option<MachineTransport>,
    /// No step so far needs a power cycle: each ended cleanly, was refused
    /// before anything of it went out, or saved its Eject mark. False from
    /// the start of a send until it ends, so a crash in the middle keeps
    /// the reset mark.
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
            && let Err(why) =
                save_marks(&self.config_dir, &self.machine.id, true, EjectChange::Keep)
        {
            return Err(TransportError::Refused(not_marked(&why)));
        }
        self.sent_steps += 1;
        self.clean = false;
        let mut ctl = WatchMarks {
            inner: ctl,
            config_dir: &self.config_dir,
            machine: &self.machine.id,
            watched: false,
            send_only: self.profile.is_send_only(),
        };
        let sent = inner.send_job(job, name, log, &mut ctl);
        let (needs_reset, eject) = step_marks(&sent, ctl.watched, self.profile.is_send_only());
        let no_power_cycle = !needs_reset
            && match save_marks(&self.config_dir, &self.machine.id, false, eject) {
                Ok(()) => true,
                Err(why) => {
                    say_on_stderr!("warning: cannot save how the job ended: {why}");
                    // An Eject mark that is not on disk keeps the
                    // power-cycle mark (the safe side); without one the
                    // close clears the reset mark again.
                    !matches!(eject, EjectChange::Set(Some(_)))
                }
            };
        if no_power_cycle {
            self.clean = true;
        } else {
            // The plotter may hold part of the job, or its Eject mark could
            // not be saved. The reset mark is saved again, in case anything
            // cleared it while the job ran.
            let (m, p, f) = (&self.machine, &self.profile, &self.found);
            if let Err(why) = keep_mark(&self.devices, &self.config_dir, m, p, f) {
                say_on_stderr!("warning: cannot save that the plotter needs a reset: {why}");
            }
        }
        sent
    }
}

impl Drop for UsbSend {
    /// Closes the link, then clears the reset mark when no step needs a
    /// power cycle. An Eject mark stays until the person confirms it.
    fn drop(&mut self) {
        drop(self.inner.take());
        if !self.clean {
            return;
        }
        match save_marks(&self.config_dir, &self.machine.id, false, EjectChange::Keep) {
            Ok(()) => lock(&self.devices).unwatch(&self.machine.id),
            // The mark stays: the next send asks for a reset, the safe side.
            Err(why) => say_on_stderr!("warning: cannot clear the reset mark: {why}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(end_confirmed: bool) -> Result<SendReport, TransportError> {
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: 64,
            end_confirmed,
        })
    }

    /// The marks of a send-only cutter for `sent`, watched or not: the
    /// same both ways.
    fn send_only(sent: Result<SendReport, TransportError>) -> (bool, EjectChange) {
        let marks = step_marks(&sent, false, true);
        assert_eq!(step_marks(&sent, true, true), marks, "{sent:?}");
        marks
    }

    #[test]
    fn a_send_only_failure_after_bytes_needs_a_reset_and_no_eject() {
        for sent in [
            Err(TransportError::NeedsReset("cut off".into())),
            Err(TransportError::Io("gone".into())),
            Err(TransportError::Stopped),
        ] {
            assert_eq!(send_only(sent), (true, EjectChange::Set(None)));
        }
    }

    #[test]
    fn send_only_eject_rows_keep_the_power_cycle_mark_and_no_eject() {
        for sent in [
            Err(TransportError::NeedsEject("stopped".into())),
            Err(TransportError::StoppedBeforeHome),
            Err(TransportError::CancelledAtPlotter),
        ] {
            assert_eq!(send_only(sent), (true, EjectChange::Set(None)));
        }
    }

    #[test]
    fn a_send_only_end_or_refusal_leaves_no_mark() {
        for sent in [
            report(false),
            report(true),
            Err(TransportError::StoppedNothingSent),
            Err(TransportError::Refused("busy".into())),
        ] {
            assert_eq!(send_only(sent), (false, EjectChange::Set(None)));
        }
    }
}
