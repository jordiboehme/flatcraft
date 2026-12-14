//! The device watch: which Silhouette plotters are connected right now, which
//! one belongs to a machine, and whether a plotter was switched off and on.
//! It only lists plotters (`Finder::find`), it never opens one.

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

/// How the plotter being watched for a reset is recognised.
#[derive(Debug, Clone)]
enum Who {
    Serial(String),
    Port(String),
}

impl Who {
    fn is(&self, f: &Found) -> bool {
        match self {
            Who::Serial(s) => f
                .serial
                .as_deref()
                .is_some_and(|x| x.eq_ignore_ascii_case(s)),
            Who::Port(p) => &f.port == p,
        }
    }
}

#[derive(Debug, Clone)]
struct Watched {
    machine: MachineId,
    who: Who,
    /// A poll did not find the plotter.
    gone: bool,
    /// A poll found it again after it was gone.
    back: bool,
}

/// Tracks the connected plotters between polls.
pub struct DeviceWatch {
    finder: Box<dyn Finder>,
    found: Vec<Found>,
    watched: Option<Watched>,
}

/// True if the found plotter is of the profile's model: the same USB ids, or
/// ids that belong to the same system preset (a model with two product ids).
fn same_model(f: &Found, profile: &PlotterProfile) -> bool {
    let TransportSpec::Usb { vid, pid } = profile.transport else {
        return false;
    };
    if (f.vid, f.pid) == (vid, pid) {
        return true;
    }
    match (preset_for(f.vid, f.pid), preset_for(vid, pid)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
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
    /// went away or came back.
    pub fn poll(&mut self) {
        self.found = self.finder.find();
        if let Some(w) = &mut self.watched {
            if self.found.iter().any(|f| w.who.is(f)) {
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

    /// The plotter that belongs to `m`, whose profile is `profile`.
    ///
    /// A saved serial is binding: only a plotter with that serial (any case)
    /// is taken, never one without a serial. Without a saved serial exactly
    /// one plotter of the model is taken.
    pub fn plotter_for(&self, m: &Machine, profile: &PlotterProfile) -> Result<Found, PlotterPick> {
        let same: Vec<&Found> = self
            .found
            .iter()
            .filter(|f| same_model(f, profile))
            .collect();
        if let Some(serial) = &m.serial {
            return match same.iter().find(|f| {
                f.serial
                    .as_deref()
                    .is_some_and(|s| s.eq_ignore_ascii_case(serial))
            }) {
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
    /// switch off and on. The plotter is the one [`DeviceWatch::plotter_for`]
    /// picks, watched by its serial, or by its port when it reports none. When
    /// no plotter can be picked (none, several, or the wrong serial) nothing is
    /// watched. Calling it again starts over.
    pub fn watch_for_reset(&mut self, m: &Machine, profile: &PlotterProfile) {
        self.watched = self.plotter_for(m, profile).ok().map(|f| Watched {
            machine: m.id.clone(),
            who: match f.serial {
                Some(s) => Who::Serial(s),
                None => Who::Port(f.port),
            },
            gone: false,
            back: false,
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
