//! Changing the plotter preset of a USB machine: the person picks another
//! preset of the same plotter model (its system preset or a copy of it),
//! for example to try another knife setting. Only the person does this, in
//! the window: no registry command sets a machine's preset.

use flatcraft_core::document::JobSettings;

use crate::jobs::JobRunner;
use crate::machines::{MachineId, Machines};
use crate::session::{CommandError, Origin, Session};

/// A job of the machine runs, waits or is queued.
pub const PRESET_BUSY: &str = "This machine has a job running or waiting. Let it finish, or cancel it, then pick another preset. Changing horses mid-cut never ends well.";

/// The machine carries a power-cycle or Eject mark.
pub const PRESET_MARKED: &str = "This plotter needs your attention first. Do what its line in Machines says, then pick another preset.";

/// The preset is not one of the machine's model ([`Machines::presets_for`]).
pub const PRESET_NOT_OFFERED: &str = "That preset is not made for this plotter model. Pick one from the list: this model's preset or your own copy of it.";

/// True while a job of `machine` is active in this process (queued,
/// waiting at a check, sent, cutting or paused), or another FlatCraft
/// sends to it.
fn busy(runner: &JobRunner, config_dir: &std::path::Path, machine: &MachineId) -> bool {
    runner
        .jobs()
        .iter()
        .any(|j| &j.machine == machine && j.state.is_active())
        || runner.sending_on(machine)
        || crate::locks::sending_elsewhere(config_dir, machine)
}

impl Session {
    /// Takes the open design `doc` back to its job `before`, after a preset
    /// of a machine left it as `after`: the plotter preset, and the mat,
    /// speed, force and passes that are still what the change left. What
    /// the person changed since stays. One undo step.
    pub fn design_back(
        &mut self,
        doc: u64,
        before: &JobSettings,
        after: &JobSettings,
    ) -> Result<(), CommandError> {
        let index = self.doc_index(doc)?;
        let now = self.docs[index].document.job.clone();
        let moves = now.plotter_id != before.plotter_id;
        if moves {
            let id = serde_json::json!({ "id": before.plotter_id });
            self.execute_in(doc, "job.set_plotter", id, Origin::User)?;
        }
        let mats = self
            .profiles
            .plotter(&before.plotter_id)
            .map(|p| p.media)
            .unwrap_or_default();
        let state = &mut self.docs[index];
        let document = state.document.clone();
        let job = &mut state.document.job;
        if now.media_id == after.media_id && mats.iter().any(|m| m.id == before.media_id) {
            job.media_id.clone_from(&before.media_id);
        }
        for step in &mut job.steps {
            let of = |j: &JobSettings| {
                let s = j.steps.iter().find(|s| s.id == step.id)?;
                Some((s.speed, s.force, s.passes))
            };
            let (Some(was), Some(left), Some(is)) = (of(before), of(after), of(&now)) else {
                continue;
            };
            if is.0 == left.0 {
                step.speed = was.0;
            }
            if is.1 == left.1 {
                step.force = was.1;
            }
            if is.2 == left.2 {
                step.passes = was.2;
            }
        }
        if *job != document.job {
            // With the plotter in one step, when that changed.
            if !moves {
                state.undo.record(document);
            }
            state.touch();
            state.dirty = true;
        }
        Ok(())
    }

    /// Why the preset of `machine` cannot change now ([`PRESET_BUSY`],
    /// [`PRESET_MARKED`]), as this session knows it. A change asks again
    /// inside its write ([`Session::set_machine_preset`]).
    pub fn preset_held(&self, machine: &MachineId) -> Option<&'static str> {
        self.held_in(&self.machines, machine)
    }

    /// [`Session::preset_held`] with the machines `all`.
    fn held_in(&self, all: &Machines, machine: &MachineId) -> Option<&'static str> {
        if busy(&self.jobs, &self.config_dir, machine) {
            Some(PRESET_BUSY)
        } else if all.get(machine).is_some_and(|m| m.has_mark()) {
            Some(PRESET_MARKED)
        } else {
            None
        }
    }

    /// Points the person's USB `machine` at the plotter preset `preset_id`,
    /// one of [`Machines::presets_for`]. Refused while a job of the
    /// machine is running or waiting ([`PRESET_BUSY`]; the jobs were
    /// planned for the old preset) and while the machine has a mark
    /// ([`PRESET_MARKED`]). Both are checked again inside the machines
    /// write, so a job or a mark from another window or process counts.
    /// The same preset again changes and writes nothing. A failed write
    /// keeps the change in this session, with the reason.
    pub fn set_machine_preset(
        &mut self,
        machine: &MachineId,
        preset_id: &str,
    ) -> Result<(), String> {
        if self
            .machines
            .get(machine)
            .is_some_and(|m| m.profile_id == preset_id)
        {
            return Ok(());
        }
        let check = |all: &Machines| -> Result<(), &'static str> {
            if let Some(why) = self.held_in(all, machine) {
                Err(why)
            } else if !all
                .presets_for(&self.profiles, machine)
                .iter()
                .any(|p| p.id == preset_id)
            {
                Err(PRESET_NOT_OFFERED)
            } else {
                Ok(())
            }
        };
        // First on this session's copy, so a refusal writes nothing.
        check(&self.machines)?;
        let mut refused = None;
        let (fresh, written) = Machines::update(&self.config_dir, &self.machines, |all| {
            if all.get(machine).is_some_and(|m| m.profile_id == preset_id) {
                return;
            }
            match check(all) {
                Err(why) => refused = Some(why),
                Ok(()) => all.put_profile(machine, preset_id),
            }
        });
        let preset_of = |all: &Machines| all.get(machine).map(|m| m.profile_id.clone());
        if preset_of(&fresh) != preset_of(&self.machines) {
            // The material machine and the blade may differ for the new
            // preset, also when another window picked it meanwhile.
            self.materials.revision += 1;
        }
        self.machines = fresh;
        if let Some(why) = refused {
            return Err(why.to_string());
        }
        written.map_err(|e| format!("The machines could not be saved: {e}"))
    }
}
