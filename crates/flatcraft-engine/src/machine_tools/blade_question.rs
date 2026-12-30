//! "Which blade is in your ...?": asked once for a machine whose blade
//! FlatCraft steers, while nobody said which one it is. This is the one
//! place that decides whether to ask. Only the person answers, in the
//! window: none of this is a registry command.

use flatcraft_core::document::{Step, Tool};
use flatcraft_device::{PlotterProfile, Protocol, TransportSpec};
use serde_json::{Value, json};

use super::{
    MachineTool, TOOL_GONE, blade_name, checked_angle, checked_name, checked_offset, is_silhouette,
    list_before, preset_of, usable,
};
use crate::jobs::state::CheckReason;
use crate::jobs::{FrozenJob, JobId, JobState};
use crate::machines::{self, Machine, MachineId, Machines, blade_of_cuts};
use crate::session::Session;
use crate::step_tools::steered_mm;

/// The id that switches the question off for every machine
/// (`Preferences.hidden_tips`).
pub const BLADE_TIP: &str = "tools.which_blade";

/// Refusal of an answer when the question is not open any more.
pub const ANSWERED: &str = "This question is answered already. The blade stays as it is.";
const BLADE_CHANGED: &str =
    "This blade was changed since, so it stays as it is. You find it in Machines.";

/// Two offsets that are the same, mm.
const SAME_MM: f64 = 1e-6;

/// The open question about a machine.
#[derive(Debug, Clone, PartialEq)]
pub struct BladeQuestion {
    pub machine: MachineId,
    /// What the machine is called.
    pub name: String,
    /// The offset its cuts have until somebody answers, mm.
    pub offset_mm: f64,
    /// The offsets the blade files name for 45 and for 60 degrees here, mm.
    pub at_45: Option<f64>,
    pub at_60: Option<f64>,
}

impl BladeQuestion {
    pub fn named(&self, angle_deg: f64) -> Option<f64> {
        if angle_deg == 45.0 {
            self.at_45
        } else if angle_deg == 60.0 {
            self.at_60
        } else {
            None
        }
    }
}

/// An answer that was stored, for its notice and its Undo
/// ([`Session::take_blade_back`]).
#[derive(Debug, Clone, PartialEq)]
pub struct BladeSet {
    /// `None` for a blade picked by name whose maker says no angle.
    pub angle_deg: Option<f64>,
    /// The name of a blade picked by name.
    pub named: Option<String>,
    pub offset_mm: f64,
    /// The person typed the offset; else it is the one of the blade files.
    pub typed: bool,
    /// The offset of before.
    pub was_mm: f64,
    /// What the blade was called after the answer.
    called: String,
    /// The question was put away before the answer.
    put_away: bool,
    /// The blade before the answer.
    before: MachineTool,
    /// The blade was not on a list; and `Machine.blade` then.
    unlisted: Option<Option<String>>,
}

impl BladeSet {
    /// The id of the blade that was answered for.
    pub fn blade_id(&self) -> &str {
        &self.before.id
    }
}

/// A blade picked from the list of blades ([`Session::pick_blade`]).
#[derive(Debug, Clone, PartialEq)]
pub enum PickedBlade {
    /// A 45 or 60 degree blade of any maker.
    Angle(f64),
    /// The same with the offset the person typed, where no file names one.
    Typed { angle_deg: f64, offset_mm: f64 },
    /// The id of a blade to pick by name.
    Named(String),
}

/// What the person said about a blade.
struct Said {
    angle_deg: Option<f64>,
    offset_mm: f64,
    typed: bool,
    named: Option<String>,
}

/// What the start check of a job says about the blade.
#[derive(Debug, Clone, PartialEq)]
pub enum BladeOfJob {
    /// The question is open for the machine called `name`, and the job cuts
    /// with that blade. `again`: the job is run again, so it keeps its bytes
    /// whatever the person picks.
    NotKnown { name: String, again: bool },
    /// The job was made with `was_mm`; its blade has `now_mm` since.
    Older { was_mm: f64, now_mm: f64 },
}

impl BladeOfJob {
    /// The line of the start check about it: the window and an agent have
    /// the same words.
    pub fn line(&self) -> String {
        // As the fields of the window show an offset.
        let mm = |v: f64| (v * 1000.0).round() / 1000.0;
        match self {
            BladeOfJob::NotKnown { name, again } => {
                // A job run again keeps its bytes, so a new send of it sets
                // nothing.
                let how = if *again {
                    "Pick your blade in Machines for the next job."
                } else {
                    "To set it, cancel this job, pick your blade in Machines and send it again."
                };
                format!(
                    "FlatCraft does not know which blade is in your {name}. With the wrong offset small circles do not close. {how}"
                )
            }
            BladeOfJob::Older { was_mm, now_mm } => format!(
                "This job was made with a blade offset of {} mm, and your blade has {} mm now. To use that, cancel this job and send it again.",
                mm(*was_mm),
                mm(*now_mm)
            ),
        }
    }
}

/// Whether the cuts of `preset` go to a real cutter that takes the path as
/// FlatCraft steers it: a plotter on USB, or an HPGL file for one. A GPGL file
/// is for a plotter that corrects the corners itself, and the simulator moves
/// no blade.
fn steers_a_cutter(preset: &PlotterProfile) -> bool {
    let cutter = match preset.transport {
        TransportSpec::Usb { .. } => true,
        TransportSpec::File { .. } => matches!(preset.protocol, Protocol::Hpgl { .. }),
        TransportSpec::Simulator | TransportSpec::Test => false,
    };
    cutter && steered_mm(preset).is_some()
}

impl Session {
    /// Whether somebody said which blade the machine `m` cuts with
    /// ([`Session::blade_said`]). `None` where there is nothing to ask:
    /// FlatCraft steers no blade there ([`steers_a_cutter`]), or it is a
    /// Silhouette, whose preset has the right offset.
    pub fn blade_known(&self, m: &Machine) -> Option<bool> {
        let preset = self.profiles.plotter(&m.profile_id).ok()?;
        if is_silhouette(&preset) {
            return None;
        }
        self.blade_said(m)
    }

    /// Whether the blade in `m` can be picked from the list of blades: nobody
    /// said yet which one it is. Also on a Silhouette, which is never asked.
    pub fn blade_to_pick(&self, m: &Machine) -> bool {
        self.blade_said(m) == Some(false)
    }

    /// Whether the offset of the blade in `m` is one somebody chose: typed
    /// for the blade or in the preset. The angle alone sets none, so it counts
    /// only while the blade files name no other offset for it than the one the
    /// blade is steered with. `None` where FlatCraft steers no blade.
    fn blade_said(&self, m: &Machine) -> Option<bool> {
        let preset = self.profiles.plotter(&m.profile_id).ok()?;
        if preset.id != m.profile_id || !steers_a_cutter(&preset) {
            return None;
        }
        let steered = steered_mm(&preset)?;
        let fits = |deg: f64| {
            let named = self.named_offset(&m.profile_id, deg);
            named.is_none_or(|mm| (mm - steered).abs() <= SAME_MM)
        };
        let said = m
            .blade_tool()
            .is_some_and(|t| t.offset_mm.is_some() || t.angle_deg.is_some_and(fits));
        Some(said || self.offset_is_typed(&preset, steered))
    }

    /// Whether the offset `mm` of `preset` is the person's: not the one of
    /// the built-in preset it comes from.
    fn offset_is_typed(&self, preset: &PlotterProfile, mm: f64) -> bool {
        let infos = self.profiles.plotters();
        let Some(root) = machines::built_in_root(&infos, &preset.id) else {
            // A preset without a parent: all its values are typed.
            return true;
        };
        self.profiles.plotter(root).is_ok_and(|root| {
            let shipped = steered_mm(&root).unwrap_or(root.blade_offset_mm);
            (mm - shipped).abs() > SAME_MM
        })
    }

    /// Whether the question about `m` is open.
    fn asks_blade(&self, m: &Machine) -> bool {
        !m.remembered.blade_answered
            && !self.prefs.hidden_tips.contains(BLADE_TIP)
            && self.blade_known(m) == Some(false)
    }

    fn question(&self, m: &Machine) -> Option<BladeQuestion> {
        if !self.asks_blade(m) {
            return None;
        }
        let preset = self.profiles.plotter(&m.profile_id).ok()?;
        Some(BladeQuestion {
            machine: m.id.clone(),
            name: m.name.clone(),
            offset_mm: steered_mm(&preset)?,
            at_45: self.named_offset(&m.profile_id, 45.0),
            at_60: self.named_offset(&m.profile_id, 60.0),
        })
    }

    /// The question on the page of `machine`, while it is open and no pen is
    /// in the machine.
    pub fn blade_question(&self, machine: &MachineId) -> Option<BladeQuestion> {
        let m = self.machines.get(machine)?;
        if m.holds().is_some_and(|t| t.tool == Tool::Pen) {
            return None;
        }
        self.question(m)
    }

    /// The question at the tool of `step` in a job on `plotter`, while it is
    /// open and the step cuts with that blade.
    pub fn blade_question_of_step(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<BladeQuestion> {
        // The Simulator plays as the plotter would cut, and moves no blade.
        if step.tool != Tool::Blade || !steers_a_cutter(plotter) {
            return None;
        }
        let m = self.machine_for_step(plotter, machine)?;
        let used = self.tool_of(step, plotter, machine).id;
        (used.as_ref() == m.blade_tool().map(|t| &t.id))
            .then(|| self.question(m))
            .flatten()
    }

    /// The blade of `step` in a job on `plotter` when FlatCraft steers it with
    /// its own offset, and the machine it is in: the offset in the preset does
    /// not count then.
    pub fn blade_with_own_offset(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<(MachineId, String)> {
        if step.tool != Tool::Blade {
            return None;
        }
        steered_mm(plotter)?;
        let m = self.machine_for_step(plotter, machine)?;
        let used = self.tool_of(step, plotter, machine);
        used.offset_mm?;
        Some((m.id.clone(), used.id?))
    }

    /// What the start check of `job` says about its blade.
    pub fn blade_of_job(&self, job: &FrozenJob) -> Option<BladeOfJob> {
        let frozen = steered_mm(&job.profile)?;
        if !steers_a_cutter(&job.profile) {
            return None;
        }
        let m = self.machines.get(&job.machine)?;
        let steps = || job.steps.iter().filter(|s| s.step.tool == Tool::Blade);
        let blade = |id: Option<&str>| blade_of_cuts(m, id);
        if self.asks_blade(m) {
            let asked = m.blade_tool().map(|t| &t.id);
            return steps()
                .any(|s| blade(s.tool_id.as_deref()).map(|t| &t.id) == asked)
                .then(|| BladeOfJob::NotKnown {
                    name: m.name.clone(),
                    again: job.again.is_some(),
                });
        }
        // A job run again keeps its bytes, and says itself what changed.
        if job.again.is_some() {
            return None;
        }
        steps().find_map(|s| {
            let was_mm = s.offset_mm.unwrap_or(frozen);
            let now_mm = blade(s.tool_id.as_deref())?.offset_mm?;
            ((was_mm - now_mm).abs() > SAME_MM).then_some(BladeOfJob::Older { was_mm, now_mm })
        })
    }

    /// Puts what the start check of `job` says about its blade first into the
    /// `info` of the check in `reply`, for an agent. It is looked up now, as
    /// the window does: the person may have picked the blade while the job
    /// waits.
    pub(crate) fn tell_blade(&self, job: JobId, reply: &mut Value) {
        let Some(info) = reply
            .pointer_mut("/check/info")
            .and_then(Value::as_array_mut)
        else {
            return;
        };
        let folder = |state: &JobState| matches!(state, JobState::Waiting(c) if c.reason == CheckReason::Folder);
        if self.jobs.get(job).is_none_or(|j| folder(&j.state)) {
            return;
        }
        let blade = self.jobs.frozen(job).and_then(|j| self.blade_of_job(&j));
        if let Some(blade) = blade {
            info.insert(0, json!(blade.line()));
        }
    }

    /// The offset `job` was made with, mm, while nobody said which blade cuts
    /// it: that of its frozen step. `None` for a job run again: it keeps the
    /// bytes of its first run, whatever the preset has now.
    pub fn unknown_offset_of_job(&self, job: &FrozenJob) -> Option<f64> {
        if !matches!(
            self.blade_of_job(job),
            Some(BladeOfJob::NotKnown { again: false, .. })
        ) {
            return None;
        }
        let m = self.machines.get(&job.machine)?;
        let asked = m.blade_tool().map(|t| &t.id);
        let step = job.steps.iter().find(|s| {
            s.step.tool == Tool::Blade
                && blade_of_cuts(m, s.tool_id.as_deref()).map(|t| &t.id) == asked
        })?;
        step.offset_mm.or_else(|| steered_mm(&job.profile))
    }

    /// The person's answer: the blade in `machine` has `angle_deg`, and the
    /// offset `typed_mm`, else the one its blade file names. Refused when no
    /// file names one, and when the question was answered meanwhile, in
    /// another window for example.
    pub fn answer_blade(
        &mut self,
        machine: &MachineId,
        angle_deg: f64,
        typed_mm: Option<f64>,
    ) -> Result<BladeSet, String> {
        let angle_deg = checked_angle(angle_deg)?;
        let typed = typed_mm.map(checked_offset).transpose()?;
        self.store_answer(machine, |s, m| {
            if m.remembered.blade_answered || s.blade_known(m) != Some(false) {
                return Err(ANSWERED.into());
            }
            s.said_angle(m, angle_deg, typed)
        })
    }

    /// The blade in `machine` is the one `picked` from the list. That works
    /// also once the question was put away, or closed by a written file,
    /// while nobody said which blade it is.
    pub fn pick_blade(
        &mut self,
        machine: &MachineId,
        picked: &PickedBlade,
    ) -> Result<BladeSet, String> {
        self.store_answer(machine, |s, m| match picked {
            PickedBlade::Angle(deg) => s.said_angle(m, checked_angle(*deg)?, None),
            PickedBlade::Typed {
                angle_deg,
                offset_mm,
            } => {
                let typed = checked_offset(*offset_mm)?;
                s.said_angle(m, checked_angle(*angle_deg)?, Some(typed))
            }
            PickedBlade::Named(id) => {
                let blade = s.named_blade(id)?;
                Ok(Said {
                    angle_deg: blade.angle_deg,
                    offset_mm: checked_offset(blade.offset_mm.unwrap_or_default())?,
                    typed: false,
                    named: Some(blade.name.clone()),
                })
            }
        })
    }

    fn said_angle(&self, m: &Machine, deg: f64, typed: Option<f64>) -> Result<Said, String> {
        let named = self.named_offset(&m.profile_id, deg);
        Ok(Said {
            angle_deg: Some(deg),
            offset_mm: (typed.or(named)).ok_or("Type the offset of the blade, in millimetres.")?,
            typed: typed.is_some(),
            named: None,
        })
    }

    /// Stores what `said` gives for the blade in `machine`, while nobody
    /// said it before.
    fn store_answer(
        &mut self,
        machine: &MachineId,
        said: impl FnOnce(&Self, &Machine) -> Result<Said, String>,
    ) -> Result<BladeSet, String> {
        self.update_machine(machine, |s, m| {
            if !s.blade_to_pick(m) {
                return Err(ANSWERED.into());
            }
            s.no_job_cuts(machine)?;
            let said = said(s, m)?;
            let preset = preset_of(s, m)?;
            let was_mm = steered_mm(&preset).unwrap_or(preset.blade_offset_mm);
            let (id, unlisted) = on_the_list(s, m)?;
            let before = m.tool(&id).ok_or(TOOL_GONE)?.clone();
            let name = (said.named.clone()).or(said.angle_deg.map(blade_name));
            // A name the person gave stays.
            let name = name.filter(|name| {
                before.has_given_name(&s.materials.data)
                    && checked_name(&m.tools, name, Some(&id)).is_ok()
            });
            let blade = usable(&mut m.tools, &id)?;
            blade.rest.remove("angle_deg");
            blade.angle_deg = said.angle_deg;
            blade.set_offset(said.offset_mm);
            if let Some(name) = name {
                blade.name = name;
            }
            let called = blade.name.clone();
            let put_away = std::mem::replace(&mut m.remembered.blade_answered, true);
            Ok(BladeSet {
                angle_deg: said.angle_deg,
                named: said.named,
                offset_mm: said.offset_mm,
                typed: said.typed,
                was_mm,
                called,
                put_away,
                before,
                unlisted,
            })
        })
    }

    /// Undoes [`Session::answer_blade`] and [`Session::pick_blade`]: the
    /// blade is as it was, and so is the question. Refused when the blade was changed since.
    pub fn take_blade_back(&mut self, machine: &MachineId, was: &BladeSet) -> Result<(), String> {
        self.update_machine(machine, |s, m| {
            s.no_job_cuts(machine)?;
            let only = m.tools.len() == 1;
            let blade = usable(&mut m.tools, &was.before.id)?;
            if blade.angle_deg != was.angle_deg || blade.offset_mm != Some(was.offset_mm) {
                return Err(BLADE_CHANGED.into());
            }
            let set_name = blade.name == was.called;
            blade.angle_deg = was.before.angle_deg;
            blade.offset_mm = was.before.offset_mm;
            for (key, value) in &was.before.rest {
                (blade.rest.entry(key.clone())).or_insert_with(|| value.clone());
            }
            if set_name {
                blade.name.clone_from(&was.before.name);
            }
            let as_before = *blade == was.before;
            if let Some(last_in) = was.unlisted.as_ref().filter(|_| only && as_before) {
                m.new_blade_at = m.tools.remove(0).new_blade_at;
                m.blade.clone_from(last_in);
            }
            m.remembered.blade_answered = was.put_away;
            Ok(())
        })
    }

    /// "I don't know", the X, and a job that was started with the question
    /// open: the machine is not asked about again. Nothing else changes.
    pub fn leave_blade_question(&mut self, machine: &MachineId) -> Result<(), String> {
        self.mark_blade_question(machine, true)
    }

    /// The Undo of the X.
    pub fn ask_blade_again(&mut self, machine: &MachineId) -> Result<(), String> {
        self.mark_blade_question(machine, false)
    }

    fn mark_blade_question(&mut self, machine: &MachineId, answered: bool) -> Result<(), String> {
        self.update_machine(machine, |_, m| {
            m.remembered.blade_answered = answered;
            Ok(())
        })
    }

    /// "Another one...": puts the blade that is in `machine` on its list as
    /// it is, so its offset can be typed there, and returns its id. No cut
    /// changes, and the question stays open until one is typed.
    pub fn list_the_blade(&mut self, machine: &MachineId) -> Result<String, String> {
        let m = self.machines.get(machine);
        if let Some(blade) = m.and_then(Machine::blade_tool) {
            return Ok(blade.id.clone());
        }
        self.update_machine(machine, |s, m| {
            s.no_job_cuts(machine)?;
            Ok(on_the_list(s, m)?.0)
        })
    }

    /// The person says that the blade in `machine`, which has no list of
    /// tools, has a numbered cap: the blade goes on a list with it. Returns
    /// its id.
    pub fn give_the_blade_a_cap(&mut self, machine: &MachineId) -> Result<String, String> {
        self.update_machine(machine, |s, m| {
            s.no_job_cuts(machine)?;
            let id = on_the_list(s, m)?.0;
            let unless_said = s.cap_unless_said(m, &id);
            if let Some(blade) = m.tools.iter_mut().find(|t| t.id == id) {
                blade.set_cap(true, unless_said);
            }
            Ok(id)
        })
    }

    /// Whether [`Session::ask_blades_again`] brings a question back.
    pub fn blade_questions_left(&self) -> bool {
        let mut all = self.machines.list.iter();
        all.any(|m| m.remembered.blade_answered && self.blade_known(m) == Some(false))
    }

    /// "Show all hints" in Settings: asks again about every machine whose
    /// blade is still not known. What cannot be written is not done: the
    /// session stays with the machines as they were.
    pub fn ask_blades_again(&mut self) -> std::io::Result<()> {
        let left: Vec<MachineId> = (self.machines.list.iter())
            .filter(|m| m.remembered.blade_answered && self.blade_known(m) == Some(false))
            .map(|m| m.id.clone())
            .collect();
        if left.is_empty() {
            return Ok(());
        }
        let mut before = None;
        let (fresh, written) = Machines::update(&self.config_dir, &self.machines, |all| {
            before = Some(all.clone());
            for m in all.list.iter_mut().filter(|m| left.contains(&m.id)) {
                m.remembered.blade_answered = false;
            }
        });
        self.take_machines(match &written {
            Ok(()) => fresh,
            Err(_) => before.unwrap_or(fresh),
        });
        written
    }
}

/// The id of the blade that is in `m`, on its list from now on. The second
/// value is set when it was not on one: `Machine.blade` of before.
fn on_the_list(s: &Session, m: &mut Machine) -> Result<(String, Option<Option<String>>), String> {
    if let Some(blade) = m.blade_tool() {
        return Ok((blade.id.clone(), None));
    }
    let last_in = m.blade.clone();
    let tools = list_before(s, m, None, true);
    m.take_list(tools);
    // From now on each blade has its own.
    m.new_blade_at = None;
    let blade = m.blade_tool().ok_or(TOOL_GONE)?;
    Ok((blade.id.clone(), Some(last_in)))
}
