//! The device watch: which Silhouette plotters are connected right now, which
//! one belongs to a machine, and whether a plotter was switched off and on.
//! It only lists plotters (`Finder::try_find`), it never opens one.

use flatcraft_device::link::{Finder, Found};
use flatcraft_device::presets::preset_for;
use flatcraft_device::{PlotterProfile, TransportSpec};

use crate::machines::{Machine, MachineId};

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

/// How the plotter being watched for a reset is recognised.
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
    /// A poll did not find the plotter.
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

/// Tracks the connected plotters between polls.
pub struct DeviceWatch {
    finder: Box<dyn Finder>,
    found: Vec<Found>,
    watched: Option<Watched>,
}

impl DeviceWatch {
    pub fn new(finder: Box<dyn Finder>) -> Self {
        DeviceWatch {
            finder,
            found: Vec::new(),
            watched: None,
        }
    }

    /// Lists the connected plotters now and notes whether the watched one
    /// went away or came back. A listing that fails (`Finder::try_find`) is
    /// ignored: the list and the watch stay as they were, so it is never taken
    /// for a plotter that went away.
    pub fn poll(&mut self) {
        // A failed listing says nothing about the plotters: change nothing.
        let Ok(found) = self.finder.try_find() else {
            return;
        };
        self.found = found;
        if let Some(w) = &mut self.watched {
            if self.found.iter().any(|f| w.is(f)) {
                if w.gone {
                    w.back = true;
                }
            } else {
                w.gone = true;
                w.back = false;
            }
        }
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

    /// Starts watching the plotter of `m` (whose profile is `profile`) for a
    /// switch off and on. Calling it again starts over.
    ///
    /// - With a saved serial, the plotter with that serial is watched, also
    ///   when it is not connected right now (it counts as gone, so switching
    ///   it on is seen).
    /// - Without a saved serial, the plotter [`DeviceWatch::plotter_for`]
    ///   picks is watched, by its serial or, when it reports none, by its
    ///   port. When none can be picked (none, or several) nothing is watched
    ///   and [`DeviceWatch::seen_away_and_back`] stays false.
    ///
    /// Only a plotter of the profile's model is ever the watched one.
    pub fn watch_for_reset(&mut self, m: &Machine, profile: &PlotterProfile) {
        debug_assert_eq!(profile.id, m.profile_id, "the profile of another machine");
        self.watched = ids_of(profile).and_then(|ids| {
            let saved = m.serial.as_deref().filter(|s| !s.trim().is_empty());
            let who = match saved {
                Some(s) => Who::Serial(s.to_string()),
                None => {
                    let f = self.plotter_for(m, profile).ok()?;
                    match serial_of(&f) {
                        Some(s) => Who::Serial(s.to_string()),
                        None => Who::Port(f.port),
                    }
                }
            };
            let mut w = Watched {
                machine: m.id.clone(),
                ids,
                who,
                gone: false,
                back: false,
            };
            w.gone = !self.found.iter().any(|f| w.is(f));
            Some(w)
        });
    }

    /// True if, since `watch_for_reset(m)`, a poll missed the plotter and a
    /// later poll found it again. False for a machine never watched.
    pub fn seen_away_and_back(&self, m: &Machine) -> bool {
        self.watched
            .as_ref()
            .is_some_and(|w| w.machine == m.id && w.back)
    }
}
