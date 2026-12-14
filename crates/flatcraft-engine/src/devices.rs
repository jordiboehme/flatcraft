//! The device watch: which Silhouette plotters are connected right now, which
//! one belongs to a machine, and whether a plotter went away and came back
//! (a hint for the window only: it never clears a reset mark).
//! It only lists plotters (`Finder::try_find`), it never opens one; the
//! runner opens through [`DeviceWatch::finder`].

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use flatcraft_device::link::{Finder, Found, LinkError, same_plotter};
use flatcraft_device::presets::preset_for;
use flatcraft_device::{PlotterProfile, TransportSpec};

use crate::machines::{Machine, MachineId};

/// The watch behind `devices`, also when a thread panicked while holding it:
/// its state is a list and flags, always whole.
pub fn lock(devices: &Mutex<DeviceWatch>) -> MutexGuard<'_, DeviceWatch> {
    devices.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why no single plotter could be picked for a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlotterPick {
    /// No plotter of the machine's model is connected.
    NotConnected,
    /// The machine has no saved serial and several plotters of its model are
    /// connected, so the person has to say which one.
    SeveralConnected,
    /// The machine has a saved serial, and only other plotters of its model
    /// (or ones that report no serial) are connected.
    WrongSerial,
}

/// A serial that is really one: a blank serial is none (R30).
fn serial_of(f: &Found) -> Option<&str> {
    f.serial.as_deref().filter(|s| !s.trim().is_empty())
}

/// The USB ids of the profile's model, `None` for a profile that is not USB.
fn ids_of(profile: &PlotterProfile) -> Option<(u16, u16)> {
    match profile.transport {
        TransportSpec::Usb { vid, pid } => Some((vid, pid)),
        _ => None,
    }
}

/// True if `f` is of the model with USB ids `ids`: the same ids, or ids that
/// belong to the same system preset (a model with two product ids).
fn same_ids(f: &Found, (vid, pid): (u16, u16)) -> bool {
    if (f.vid, f.pid) == (vid, pid) {
        return true;
    }
    match (preset_for(f.vid, f.pid), preset_for(vid, pid)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// How the plotter being watched is recognised.
#[derive(Debug, Clone)]
enum Who {
    Serial(String),
    /// A plotter that reports no serial, known by its port.
    Port(String),
}

#[derive(Debug, Clone)]
struct Watched {
    machine: MachineId,
    /// The USB ids of the model: no other model is ever the watched plotter.
    ids: (u16, u16),
    who: Who,
    /// The plotter was there at some point since the watch began: in the
    /// listing then, at a later poll, or it is the plotter a send went to.
    /// Only a plotter that was there can be seen going away.
    seen: bool,
    /// A poll did not find the plotter after it was there.
    gone: bool,
    /// A poll found it again after it was gone.
    back: bool,
}

impl Watched {
    fn is(&self, f: &Found) -> bool {
        same_ids(f, self.ids)
            && match &self.who {
                Who::Serial(s) => serial_of(f).is_some_and(|x| x.eq_ignore_ascii_case(s)),
                Who::Port(p) => serial_of(f).is_none() && f.port.eq_ignore_ascii_case(p),
            }
    }
}

/// Tracks the connected plotters between polls, and the plotters of the
/// machines that wait for a reset, one watch per machine.
pub struct DeviceWatch {
    finder: Arc<dyn Finder>,
    found: Vec<Found>,
    watched: Vec<Watched>,
    /// The plotters a job of this process holds open now, one job each.
    held: Vec<Found>,
    /// When the last good listing was taken.
    listed_at: Option<Instant>,
}

/// How long a listing counts as current. The window lists every 2 s, so a
/// command that asks within that time does not list again.
pub const LISTING_FRESH: Duration = Duration::from_secs(2);

impl std::fmt::Debug for DeviceWatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceWatch")
            .field("found", &self.found)
            .field("watched", &self.watched)
            .field("held", &self.held)
            .finish_non_exhaustive()
    }
}

impl DeviceWatch {
    /// A watch that lists through `finder`. Nothing is listed before the
    /// first poll.
    pub fn new(finder: Box<dyn Finder>) -> Self {
        Self::shared(Arc::from(finder))
    }

    /// [`DeviceWatch::new`] with a finder the caller keeps too (tests read
    /// their fake's logs through it).
    pub fn shared(finder: Arc<dyn Finder>) -> Self {
        DeviceWatch {
            finder,
            found: Vec::new(),
            watched: Vec::new(),
            held: Vec::new(),
            listed_at: None,
        }
    }

    /// Whether the last good listing is younger than [`LISTING_FRESH`].
    pub fn listing_is_fresh(&self) -> bool {
        self.listed_at.is_some_and(|t| t.elapsed() < LISTING_FRESH)
    }

    /// Makes the last listing count as stale, so the next
    /// [`DeviceWatch::listing_is_fresh`] says no (tests; nobody waits 2 s).
    pub fn expire_listing(&mut self) {
        self.listed_at = None;
    }

    /// The finder, to list or open without holding the watch: an open may
    /// take seconds.
    pub fn finder(&self) -> Arc<dyn Finder> {
        Arc::clone(&self.finder)
    }

    /// Lists the connected plotters now and notes whether the watched ones
    /// went away or came back. A listing that fails (`Finder::try_find`) is
    /// ignored: the list and the watch stay as they were, so it is never taken
    /// for a plotter that went away.
    pub fn poll(&mut self) {
        let listing = self.finder.try_find();
        self.take_listing(listing);
    }

    /// [`DeviceWatch::poll`] with a listing taken before, without holding
    /// the watch (`DeviceWatch::finder`). Returns false for a failed listing,
    /// which changes nothing.
    pub fn take_listing(&mut self, listing: Result<Vec<Found>, LinkError>) -> bool {
        // A failed listing says nothing about the plotters: change nothing.
        let Ok(found) = listing else {
            return false;
        };
        self.found = found;
        self.listed_at = Some(Instant::now());
        for w in &mut self.watched {
            if self.found.iter().any(|f| w.is(f)) {
                if w.gone {
                    w.back = true;
                }
                w.seen = true;
            } else if w.seen {
                w.gone = true;
                w.back = false;
            }
        }
        true
    }

    /// The plotters the last poll found.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    /// The plotter that belongs to `m`, whose profile is `profile` (the one
    /// `m.profile_id` names).
    ///
    /// A saved serial is binding: only a plotter with that serial (any case)
    /// is taken, never one without a serial. Without a saved serial exactly
    /// one plotter of the model is taken. A blank serial counts as none.
    pub fn plotter_for(&self, m: &Machine, profile: &PlotterProfile) -> Result<Found, PlotterPick> {
        debug_assert_eq!(profile.id, m.profile_id, "the profile of another machine");
        let Some(ids) = ids_of(profile) else {
            return Err(PlotterPick::NotConnected);
        };
        let same: Vec<&Found> = self.found.iter().filter(|f| same_ids(f, ids)).collect();
        let saved = m.serial.as_deref().filter(|s| !s.trim().is_empty());
        if let Some(serial) = saved {
            return match same
                .iter()
                .find(|f| serial_of(f).is_some_and(|s| s.eq_ignore_ascii_case(serial)))
            {
                Some(f) => Ok((*f).clone()),
                None if same.is_empty() => Err(PlotterPick::NotConnected),
                None => Err(PlotterPick::WrongSerial),
            };
        }
        match same.as_slice() {
            [] => Err(PlotterPick::NotConnected),
            [one] => Ok((*one).clone()),
            _ => Err(PlotterPick::SeveralConnected),
        }
    }

    /// Starts watching the plotter of `m` (whose profile is `profile`) for
    /// going away and coming back, for the window's hint (it never clears a
    /// mark). Calling it again starts over for `m`; the watches of other
    /// machines stay.
    ///
    /// - With a saved serial, the plotter with that serial is watched, also
    ///   when it is not connected right now. Only a plotter seen there can be
    ///   seen going away: one that is only switched on later is no "away and
    ///   back" until it went away again.
    /// - Without a saved serial, the plotter [`DeviceWatch::plotter_for`]
    ///   picks is watched, by its serial or, when it reports none, by its
    ///   port. When none can be picked (none, or several) nothing is watched
    ///   and [`DeviceWatch::seen_away_and_back`] stays false.
    ///
    /// Only a plotter of the profile's model is ever the watched one.
    pub fn watch_for_reset(&mut self, m: &Machine, profile: &PlotterProfile) {
        debug_assert_eq!(profile.id, m.profile_id, "the profile of another machine");
        let picked = self.plotter_for(m, profile).ok();
        self.watch(m, profile, picked.as_ref(), false);
    }

    /// Like [`DeviceWatch::watch_for_reset`], for the plotter `plotter` the
    /// last send of `m` went to: without a saved serial that plotter is
    /// watched, by its serial or its port, also when the list no longer
    /// holds it. That plotter was there (the send reached it), so a list
    /// that misses it counts as gone.
    pub fn watch_plotter(&mut self, m: &Machine, profile: &PlotterProfile, plotter: &Found) {
        debug_assert_eq!(profile.id, m.profile_id, "the profile of another machine");
        self.watch(m, profile, Some(plotter), true);
    }

    /// `was_there`: the plotter is known to have been connected (a send
    /// reached it), whatever the last listing says.
    fn watch(
        &mut self,
        m: &Machine,
        profile: &PlotterProfile,
        plotter: Option<&Found>,
        was_there: bool,
    ) {
        self.unwatch(&m.id);
        let Some(ids) = ids_of(profile) else { return };
        let saved = m.serial.as_deref().filter(|s| !s.trim().is_empty());
        let who = match (saved, plotter) {
            (Some(s), _) => Who::Serial(s.to_string()),
            // Only a plotter of the profile's model.
            (None, Some(f)) if same_ids(f, ids) => match serial_of(f) {
                Some(s) => Who::Serial(s.to_string()),
                None => Who::Port(f.port.clone()),
            },
            (None, _) => return,
        };
        let mut w = Watched {
            machine: m.id.clone(),
            ids,
            who,
            seen: false,
            gone: false,
            back: false,
        };
        let here = self.found.iter().any(|f| w.is(f));
        w.seen = here || was_there;
        w.gone = !here && was_there;
        self.watched.push(w);
    }

    /// Whether `f` may be the plotter of the machine `m`, whose profile is
    /// `profile` (`None`: it could not be read). It errs on the side of
    /// yes: the plotter a watch follows for `m`; the one with `m`'s saved
    /// serial; without a saved serial, any plotter of `m`'s model; and any
    /// plotter at all when the profile is unknown.
    pub fn may_be_plotter_of(
        &self,
        m: &Machine,
        profile: Option<&PlotterProfile>,
        f: &Found,
    ) -> bool {
        if self.watched.iter().any(|w| w.machine == m.id && w.is(f)) {
            return true;
        }
        if let Some(saved) = m.serial.as_deref().filter(|s| !s.trim().is_empty()) {
            return serial_of(f).is_some_and(|s| s.eq_ignore_ascii_case(saved));
        }
        match profile {
            None => true,
            Some(p) => ids_of(p).is_some_and(|ids| same_ids(f, ids)),
        }
    }

    /// Notes that a job holds the plotter `f` now. False when another job
    /// holds it already ([`flatcraft_device::link::same_plotter`]); the
    /// caller then must not open it. [`DeviceWatch::release`] ends it.
    pub fn hold(&mut self, f: &Found) -> bool {
        if self.held.iter().any(|h| same_plotter(h, f)) {
            return false;
        }
        self.held.push(f.clone());
        true
    }

    /// The job that held `f` ([`DeviceWatch::hold`]) let go of it. Compared
    /// as [`DeviceWatch::hold`] compares. `same_plotter` is not symmetric
    /// (an entry without a serial matches a plotter with one, not the other
    /// way round), so a later entry may also match `f`. But no entry taken
    /// before `f`'s own matches it (that hold would have been refused), and
    /// the holds are scanned in the order they were taken: each release
    /// finds its own entry first.
    pub fn release(&mut self, f: &Found) {
        if let Some(i) = self.held.iter().position(|h| same_plotter(h, f)) {
            self.held.remove(i);
        }
    }

    /// Stops watching the plotter of the machine `id` (its mark was cleared).
    pub fn unwatch(&mut self, id: &MachineId) {
        self.watched.retain(|w| &w.machine != id);
    }

    /// True while the plotter of the machine `id` is watched (the machine
    /// has a reset mark; the watch serves the window's hint only).
    pub fn is_watched(&self, id: &MachineId) -> bool {
        self.watched.iter().any(|w| &w.machine == id)
    }

    /// True if, since the watch of `m` began ([`DeviceWatch::watch_for_reset`]
    /// or [`DeviceWatch::watch_plotter`]), the plotter was there, a poll
    /// missed it and a later poll found it again. A plotter that was off
    /// when the watch began and was only switched on does not count. False
    /// for a machine never watched. It never clears a mark.
    pub fn seen_away_and_back(&self, m: &Machine) -> bool {
        self.watched.iter().any(|w| w.machine == m.id && w.back)
    }
}
