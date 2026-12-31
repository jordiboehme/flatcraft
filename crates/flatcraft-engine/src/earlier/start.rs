//! Where the grid of a mat starts on the plotter. The lines of an earlier job
//! are kept from the 0,0 of the grid, so they say where it cut only while the
//! grid starts there. A value of the mat or of the plotter moves it, whether it
//! was typed, measured or came with an update.
//!
//! The start stands beside the ticks of a sheet ([`super::Ticks::start_mm`])
//! and in the outline of a job. Where none is written, as FlatCraft 0.6.0 did,
//! it is that of the preset of the machine.

use std::path::PathBuf;

use flatcraft_device::{MATS_FILE, PlotterProfile, ProfileStore};

use crate::jobs::state::FrozenJob;
use crate::machines::{self, Machine};
use crate::session::Session;

/// How far two starts may lie apart and still be the same one, mm, sideways
/// and down.
const SAME_MM: f64 = 0.05;

/// The folders that say where a mat lies now, for what has no session.
#[derive(Debug, Clone)]
pub struct Folders {
    pub(crate) config: PathBuf,
    /// Of the presets of the person and the values of the mats.
    pub(crate) profiles: PathBuf,
}

impl Folders {
    pub(crate) fn of(s: &Session) -> Self {
        Self {
            config: s.config_dir.clone(),
            profiles: s.profiles.user_dir().to_path_buf(),
        }
    }
}

/// Where the grid of one mat starts on one machine. A start that is not known
/// is like every other one: nothing is unticked for it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Starts {
    /// For a job that is made now.
    pub now: Option<[f64; 2]>,
    /// In the preset of the machine itself.
    pub preset: Option<[f64; 2]>,
}

impl Starts {
    pub(super) fn of(profiles: &ProfileStore, machine: &Machine, mat_id: &str) -> Self {
        let id = &machine.profile_id;
        let lined_up = machines::lined_up_on(profiles, id, Some(machine));
        Self {
            now: lined_up.ok().and_then(|p| start_on(&p, mat_id)),
            preset: (profiles.plotter(id).ok()).and_then(|p| start_on(&p, mat_id)),
        }
    }

    /// As the files of the presets and the mats have it now, for `machine` as
    /// its file has it. The error says which one cannot be read: what the
    /// store takes in its place may lie elsewhere. Slow.
    pub(super) fn read(at: &Folders, machine: &Machine, mat_id: &str) -> Result<Self, String> {
        let profiles = ProfileStore::load(&at.profiles).map_err(|e| e.to_string())?;
        let mats = at.profiles.join(MATS_FILE);
        let own = Some(&machine.profile_id);
        let unread = (profiles.diagnostics().iter())
            .find(|d| d.path == mats || d.id.as_ref() == own && !d.shadows_system);
        if let Some(d) = unread {
            return Err(format!("{}: {}", d.path.display(), d.reason));
        }
        let preset = profiles.plotter(&machine.profile_id);
        preset.map_err(|e| e.to_string())?;
        Ok(Self::of(&profiles, machine, mat_id))
    }

    /// The start that is meant by what is written.
    pub(super) fn meant(&self, written: Option<[f64; 2]>) -> Option<[f64; 2]> {
        written.or(self.preset)
    }

    /// Whether what was cut or ticked with the start `written` lies there for
    /// a job that is made now.
    pub(super) fn is_now(&self, written: Option<[f64; 2]>) -> bool {
        match (self.meant(written), self.now) {
            // Sums of tenths are not exact.
            (Some(a), Some(b)) => (0..2).all(|i| (a[i] - b[i]).abs() <= SAME_MM + 1e-6),
            _ => true,
        }
    }
}

fn start_on(p: &PlotterProfile, mat_id: &str) -> Option<[f64; 2]> {
    let mat = p.media.iter().find(|m| m.id == mat_id)?;
    (!mat.is_roll()).then_some([mat.grid.origin_x_mm, mat.grid.origin_y_mm])
}

/// Where the grid starts for the bytes of `job`; `None` on a roll. A job that
/// is run again has the bytes of then.
pub(crate) fn of_job(job: &FrozenJob) -> Option<[f64; 2]> {
    let made_for = (job.again.as_ref()).map_or(&job.profile, |again| &again.then.profile);
    start_on(made_for, &job.mat_id)
}

/// The start `machine` has now for the mat `mat_id`, for [`super::sheet`].
/// Only what is ticked on that mat asks, so nobody else pays for it.
pub(super) fn on_machine(s: &Session, machine: &Machine, mat_id: &str) -> Starts {
    let sheets = &machine.remembered.earlier.sheets;
    match sheets.iter().any(|e| e.mat_id == mat_id) {
        true => Starts::of(&s.profiles, machine, mat_id),
        false => Starts::default(),
    }
}
