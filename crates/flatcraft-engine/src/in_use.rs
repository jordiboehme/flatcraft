//! Which speed, force and passes were in use where.
//!
//! A person sets a force for the blade in one machine and for one material.
//! Undo and Redo bring old jobs back, and by then the design may go to
//! another machine, or another blade is in this one. So every open design
//! remembers which values were in use on which machine, blade and material,
//! and [`Session::settle_history`] keeps a value that came back only where
//! it was in use; else the material's own holds. A person who never changes
//! the machine or the blade has had every value they get back in use right
//! there, so for them Undo gives back exactly what was.

use flatcraft_core::document::{Document, JobSettings, PenRanges, Step, Tool};
use flatcraft_device::PlotterProfile;

use crate::destination::Goes;
use crate::machines::{self, MachineId};
use crate::session::{DocState, Session};
use crate::step_tools::has_several_blades;

/// The blade in a machine at one moment: its id, and when a new one went in.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BladeIn {
    pub id: Option<String>,
    pub new_at: Option<String>,
}

impl BladeIn {
    /// Whether values set for the blade `a` hold for `b`: the same kind of
    /// blade, also a new one of it. A preset without a blade is no other one.
    pub fn same(a: Option<&Self>, b: Option<&Self>) -> bool {
        let id = |b: Option<&Self>| b.and_then(|b| b.id.clone());
        id(a).zip(id(b)).is_none_or(|(a, b)| a == b)
    }
}

/// The speed, force and passes a preset allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Limits {
    speed: [u8; 2],
    force: [u8; 2],
    passes: [u32; 2],
}

impl Limits {
    pub fn of(p: &PlotterProfile) -> Self {
        Self {
            speed: p.speed_range,
            force: p.force_range,
            passes: p.passes_range,
        }
    }

    /// What a pen may draw with.
    pub fn pen(&self) -> PenRanges {
        PenRanges {
            speed: self.speed,
            force: self.force,
        }
    }

    /// Whether the value `name` ("speed", "force" or "passes") is allowed.
    fn allow(&self, name: &str, value: u32) -> bool {
        let [lo, hi] = match name {
            "speed" => self.speed.map(u32::from),
            "force" => self.force.map(u32::from),
            _ => [self.passes[0].max(1), self.passes[1]],
        };
        (lo..=hi).contains(&value)
    }
}

/// What an open design remembers about the machines it went to.
#[derive(Debug, Clone, Default)]
pub(crate) struct InUse {
    /// The values, each where it was in use, the last one last.
    values: Vec<Value>,
    /// Its last machine for each plotter model. Only the window says so.
    last: Vec<LastMachine>,
    /// It has the pick, and its preset comes in the next command.
    on_the_way: bool,
    /// The presets it was on while they were there.
    presets: Vec<String>,
    /// What the last Undo or Redo left out and nobody was told yet.
    left_out: Option<LeftOut>,
    /// The steps with the values the last Undo or Redo left out, while the
    /// document is as it left it: its revision.
    whole: Option<(u64, Vec<Step>)>,
}

/// One value a step was cut with.
#[derive(Debug, Clone, PartialEq)]
struct Value {
    name: &'static str,
    value: u32,
    material: String,
    tool: Tool,
    blade_setting: Option<u8>,
    machine: Option<MachineId>,
    blade: Option<BladeIn>,
    /// The preset of the machine allowed it then.
    allowed: bool,
    /// The design's preset then.
    plotter: String,
    /// The machine's name then, to say it also when the machine is gone.
    on: Option<String>,
}

/// A machine a design went to while it was for a plotter model.
#[derive(Debug, Clone)]
struct LastMachine {
    model: String,
    id: MachineId,
    name: String,
}

/// Whose values hold in place of those left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Instead {
    Material,
    /// The pen the person picked for the step.
    Pen,
    /// The pen's for some, the material's for others.
    Both,
}

/// The values an Undo or a Redo left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    /// "speed", "force" and "passes", in this order.
    pub values: Vec<&'static str>,
    /// The name of the machine they were in use on, when it is known.
    pub from: Option<String>,
    /// They were in use on the machine of now, and its preset does not allow
    /// them any more.
    pub not_allowed: bool,
    /// The design still has values of its own.
    pub others: bool,
    pub instead: Instead,
}

/// The values `step` has of its own, with their names.
fn values_of(step: &Step) -> impl Iterator<Item = (&'static str, u32)> {
    [
        ("speed", step.speed.map(u32::from)),
        ("force", step.force.map(u32::from)),
        ("passes", step.passes),
    ]
    .into_iter()
    .filter_map(|(name, v)| v.map(|v| (name, v)))
}

impl DocState {
    /// The document as an Undo or a Redo remembers it: with the values the one
    /// right before it left out, so going back and forth loses nothing. They
    /// hold again where they were in use.
    pub(crate) fn whole_document(&self) -> Document {
        let mut document = self.document.clone();
        if let Some((revision, steps)) = &self.in_use.whole
            && *revision == self.revision()
        {
            document.job.steps.clone_from(steps);
        }
        document
    }
}

impl Session {
    /// The blade in machine `id`.
    pub fn blade_in(&self, id: &MachineId) -> Option<BladeIn> {
        let m = self.machines.get(id)?;
        Some(BladeIn {
            // The one it comes with, while nobody picked one.
            id: (m.blade_tool().map(|t| t.id.clone())).or_else(|| self.machine_blade(id)),
            new_at: m.new_blade_mark().map(str::to_string),
        })
    }

    /// The blade each step of `job` cuts with where the design goes
    /// ([`Session::tool_of`]). With one blade it is the one in the machine.
    fn blades_in_use(&self, job: &JobSettings, goes: &Goes) -> Vec<Option<BladeIn>> {
        let own = (goes.values.as_ref()).and_then(|id| self.machines.get(id));
        let cuts = |s: &Step| s.tool == Tool::Blade;
        let plotter = (own.is_some_and(has_several_blades) && job.steps.iter().any(cuts))
            .then(|| self.profiles.plotter_unchecked(&goes.preset).ok())
            .flatten();
        let blade = |step: &Step| {
            let (m, plotter) = own.zip(plotter.as_ref())?;
            let id = self.tool_of(step, plotter, Some(&m.id)).id?;
            let new_at = m.tool(&id)?.new_blade_at.clone();
            Some(BladeIn {
                id: Some(id),
                new_at,
            })
        };
        // Which blade is in has nothing to do with a pen.
        let of = |step: &Step| {
            cuts(step)
                .then(|| blade(step).or_else(|| goes.blade.clone()))
                .flatten()
        };
        job.steps.iter().map(of).collect()
    }

    /// The open design `doc_id` got a pick and takes the preset of it in the
    /// very next command: between the two its values are in use nowhere.
    pub fn on_the_way(&mut self, doc_id: u64) {
        if let Ok(i) = self.doc_index(doc_id) {
            self.docs[i].in_use.on_the_way = true;
        }
    }

    /// Remembers the speed, force and passes of every open design as in use
    /// where the design goes now. Every command that may change something
    /// calls it first, and everything that changes where a design goes.
    pub fn note_in_use(&mut self) {
        for i in 0..self.docs.len() {
            if std::mem::take(&mut self.docs[i].in_use.on_the_way) {
                continue;
            }
            let plotter = &self.docs[i].document.job.plotter_id;
            if !self.docs[i].in_use.presets.contains(plotter)
                && self.profiles.plotter_unchecked(plotter).is_ok()
            {
                let plotter = plotter.clone();
                self.docs[i].in_use.presets.push(plotter);
            }
            let doc = &self.docs[i];
            if !(doc.document.job.steps.iter()).any(|s| values_of(s).next().is_some()) {
                continue;
            }
            let goes = self.goes_to(doc.id());
            let on = goes.values.as_ref().and_then(|id| self.machines.get(id));
            let on = on.map(|m| m.name.clone());
            let blades = self.blades_in_use(&doc.document.job, &goes);
            let doc = &mut self.docs[i];
            for (step, blade) in doc.document.job.steps.iter().zip(&blades) {
                for (name, value) in values_of(step) {
                    let v = Value {
                        name,
                        value,
                        material: step.material_id.clone(),
                        tool: step.tool,
                        blade_setting: step.blade_setting,
                        machine: goes.values.clone(),
                        blade: blade.clone(),
                        allowed: goes.limits.is_none_or(|l| l.allow(name, value)),
                        plotter: doc.document.job.plotter_id.clone(),
                        on: on.clone(),
                    };
                    let known = &mut doc.in_use.values;
                    if known.last() != Some(&v) {
                        known.retain(|k| *k != v);
                        known.push(v);
                    }
                }
            }
        }
    }

    /// The plotter model of the preset `plotter`: a design that comes back to
    /// it takes its machine again.
    pub fn plotter_model(&self, plotter: &str) -> String {
        machines::family_root(&self.profiles, plotter).unwrap_or_else(|| plotter.to_string())
    }

    /// The last machine of the open design `doc_id` for the plotter model of
    /// the preset `plotter`, with its name, also when it is gone.
    pub fn last_machine(&self, doc_id: u64, plotter: &str) -> Option<(MachineId, String)> {
        let model = self.plotter_model(plotter);
        let last = &self.docs[self.doc_index(doc_id).ok()?].in_use.last;
        let last = last.iter().find(|l| l.model == model)?;
        Some((last.id.clone(), last.name.clone()))
    }

    /// The window looked: the open design `doc_id` goes to `machine`, and
    /// comes back to it when an Undo brings its plotter model back.
    pub fn went_to(&mut self, doc_id: u64, machine: &MachineId) {
        let Ok(i) = self.doc_index(doc_id) else {
            return;
        };
        let Some(name) = self.machines.get(machine).map(|m| m.name.clone()) else {
            return;
        };
        let model = self.plotter_model(&self.docs[i].document.job.plotter_id);
        let last = &mut self.docs[i].in_use.last;
        last.retain(|l| l.model != model);
        last.push(LastMachine {
            model,
            id: machine.clone(),
            name,
        });
    }

    /// The end of an Undo or a Redo of the open design `doc_id`, which had
    /// the job `before` before it. A preset that is deleted meanwhile does not
    /// come back: the design stays on the one it was on. With another preset it takes the last
    /// machine it had for that plotter model again, while no pick of the
    /// person counts. Then every speed, force and number of passes that was
    /// not in use on the machine, blade and material of now goes, and the
    /// material's own holds again. So does one the preset allowed there and
    /// does not allow any more: a preset can change in place. Part of that Undo, so no step of its own.
    /// Returns the names of what it left out.
    pub(crate) fn settle_history(
        &mut self,
        doc_id: u64,
        before: &JobSettings,
    ) -> Vec<&'static str> {
        let Ok(i) = self.doc_index(doc_id) else {
            return Vec::new();
        };
        let there = |id: &str| self.profiles.plotter_unchecked(id).is_ok();
        let now = &self.docs[i].document.job.plotter_id;
        if !there(now) && self.docs[i].in_use.presets.contains(now) && there(&before.plotter_id) {
            let job = &mut self.docs[i].document.job;
            job.plotter_id.clone_from(&before.plotter_id);
            job.media_id.clone_from(&before.media_id);
            self.docs[i].touch();
        }
        if self.docs[i].document.job.plotter_id != before.plotter_id {
            self.back_to_last(doc_id);
        }
        let goes = self.goes_to(doc_id);
        let on = goes.values.as_ref().and_then(|id| self.machines.get(id));
        let on = on.map(|m| m.name.clone());
        let blades = self.blades_in_use(&self.docs[i].document.job, &goes);
        let state = &mut self.docs[i];
        let plotter_id = state.document.job.plotter_id.clone();
        let mut from = None;
        let mut not_allowed = true;
        let mut gone: Vec<&'static str> = Vec::new();
        let known = &state.in_use.values;
        let whole = state.document.job.steps.clone();
        for (step, blade) in state.document.job.steps.iter_mut().zip(&blades) {
            let cut = step.clone();
            for (name, value) in values_of(&cut) {
                let same = |v: &&Value| {
                    v.name == name
                        && v.value == value
                        && v.material == cut.material_id
                        && v.tool == cut.tool
                        && v.blade_setting == cut.blade_setting
                };
                let here = |v: &Value| {
                    v.machine == goes.values && BladeIn::same(v.blade.as_ref(), blade.as_ref())
                };
                // Without a machine a value was for no other one, unless it
                // was in use on another one too.
                let elsewhere = |v: &Value| v.machine.is_some() && !here(v);
                let free = !known.iter().filter(same).any(elsewhere);
                let counts = |v: &&Value| here(v) || free && v.machine.is_none();
                let mut there = known.iter().filter(same).filter(counts).peekable();
                let was_here = there.peek().is_some();
                let allowed = goes.limits.is_none_or(|l| l.allow(name, value));
                // One that was never allowed (a project of another computer)
                // comes back as it was.
                if was_here && (allowed || !there.any(|v| v.allowed)) {
                    continue;
                }
                not_allowed &= was_here;
                match name {
                    "speed" => step.speed = None,
                    "force" => step.force = None,
                    _ => step.passes = None,
                }
                // The job that came back was on this preset.
                let then = |v: &&Value| same(v) && v.plotter == plotter_id && v.machine.is_some();
                from = from.or_else(|| match was_here {
                    true => on.clone(),
                    false => known.iter().rev().find(then)?.on.clone(),
                });
                if !gone.contains(&name) {
                    gone.push(name);
                }
            }
            step.settle_values_for(goes.limits.map(|l| l.pen()));
        }
        // A picked pen takes its own value again: what stands there as
        // before was not left out.
        let (mut pens, mut materials) = (false, false);
        gone.retain(|name| {
            let of = |s| values_of(s).find(|v| v.0 == *name).map(|v| v.1);
            let mut left = false;
            for (now, was) in state.document.job.steps.iter().zip(&whole) {
                if of(now) != of(was) {
                    left = true;
                    pens |= of(now).is_some();
                    materials |= of(now).is_none();
                }
            }
            left
        });
        let order = ["speed", "force", "passes"];
        gone.sort_by_key(|n| order.iter().position(|o| o == n));
        state.in_use.left_out = (!gone.is_empty()).then(|| LeftOut {
            values: gone.clone(),
            from,
            not_allowed,
            others: (state.document.job.steps.iter()).any(|s| values_of(s).next().is_some()),
            instead: match (pens, materials) {
                (true, true) => Instead::Both,
                (true, false) => Instead::Pen,
                (false, _) => Instead::Material,
            },
        });
        state.in_use.whole = None;
        if !gone.is_empty() {
            state.touch();
            state.in_use.whole = Some((state.revision(), whole));
        }
        gone
    }

    /// What the last Undo or Redo of each open design left out, once.
    pub fn take_left_out(&mut self) -> Vec<(u64, LeftOut)> {
        let docs = self.docs.iter_mut();
        docs.filter_map(|d| Some((d.id(), d.in_use.left_out.take()?)))
            .collect()
    }
}
