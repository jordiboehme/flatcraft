//! Where the job of a design goes: the one answer to "which machine and
//! which preset", for the plan and its picture, the times, the values of
//! the material, the window's button and cards, the agents' replies and the
//! bytes that are sent.
//!
//! A design names a plotter preset, not a machine. The person can pick the
//! machine in the window ([`Session::pick_machine`]); without a pick it is
//! [`crate::machines::Machines::for_plotter`]. The machine may work with
//! another preset of the same model, and the job is planned with that one.
//!
//! What a design *is* - its objects, bridges, arrangements and the cut the
//! Layout canvas draws - stays on the design's own preset
//! ([`crate::commands::knife_of`]): a machine that gets another preset
//! changes no design.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, PoisonError};

use flatcraft_core::document::{Document, Step};
use flatcraft_device::{PlotterProfile, Protocol, TransportSpec};

use crate::commands::profile_error;
use crate::cutlog::{CutEntry, CutLanguage, Here};
use crate::in_use::{BladeIn, Limits};
use crate::machines::{self, Machine, MachineId, MachineKind, Machines};
use crate::session::{CommandError, Session};
use crate::troubleshoot::LastGood;

/// Where a job goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Destination {
    /// The person's machine; `None` for a simulator, which is no machine,
    /// and for a preset no machine uses.
    pub machine: Option<Machine>,
    /// The preset the job is planned with there.
    pub plotter: PlotterProfile,
}

/// [`Destination`] as part of a key: a plan, a simulation or the time of a
/// step is of a machine (its blade and the person's setting for it) and of
/// a preset. Either can change while the design stays as it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct Goes {
    pub machine: Option<MachineId>,
    pub preset: String,
    /// The machine whose blade and settings the job uses: `machine`, and on
    /// a simulator the one of the plotter it plays.
    pub values: Option<MachineId>,
    /// The blade in that machine.
    pub blade: Option<BladeIn>,
    /// What the preset allows; `None` while it cannot be read. A preset can
    /// change in place, with the same id.
    pub limits: Option<Limits>,
}

impl Destination {
    /// The machine whose blade and "Your setting" the job uses. `None`: the
    /// one of the plotter (a simulator plays as its plotter would cut).
    pub fn machine_id(&self) -> Option<&MachineId> {
        self.machine.as_ref().map(|m| &m.id)
    }
}

/// The answers worked out so far, while what they were read from is the
/// same: with no machine on the design's very preset the plotter model of
/// every machine is resolved, too much for every frame.
#[derive(Debug, Default)]
pub(crate) struct Memo(Mutex<Option<Answers>>);

#[derive(Debug)]
struct Answers {
    profiles: u64,
    developer: bool,
    machines: Machines,
    /// By the design's preset and the pick: where it goes.
    found: HashMap<(String, Option<MachineId>), Goes>,
}

impl Session {
    /// The machine the person picked for the open design `doc_id`.
    pub fn machine_pick(&self, doc_id: u64) -> Option<&MachineId> {
        self.machine_picks.get(&doc_id)
    }

    /// The person's pick in the window: the job of the open design `doc_id`
    /// goes to `machine` while that fits its plotter; `None` forgets the
    /// pick. Never an agent's, and never saved.
    pub fn pick_machine(&mut self, doc_id: u64, machine: Option<MachineId>) {
        self.note_in_use();
        // A pick of another model counts once the design has its preset.
        // Until then the design stays where it is.
        let i = self.doc_index(doc_id).ok();
        let plotter = i.map(|i| self.docs[i].document.job.plotter_id.clone());
        let stays = (machine.as_ref().zip(plotter))
            .filter(|(m, p)| self.machine_with(Some(m), p).as_ref() != Some(m))
            .and_then(|_| self.goes_to(doc_id).machine);
        match stays {
            Some(now) => self.machine_keeps.insert(doc_id, now),
            None => self.machine_keeps.remove(&doc_id),
        };
        match machine {
            Some(m) => self.machine_picks.insert(doc_id, m),
            None => self.machine_picks.remove(&doc_id),
        };
    }

    /// Keeps the open design `doc_id` on `machine`, where it goes already,
    /// while no pick of the person counts. The window calls it, so that a new
    /// machine or a job on another one moves no design. It is no pick, and
    /// it never takes the place of one.
    pub fn keep_on(&mut self, doc_id: u64, machine: MachineId) {
        self.machine_keeps.insert(doc_id, machine);
    }

    /// Keeps the open design `doc_id`, which came back to another preset, on
    /// the last machine the window saw it on for that plotter model, while it
    /// can still go there. A pick of the person that fits counts first.
    pub(crate) fn back_to_last(&mut self, doc_id: u64) {
        let Ok(i) = self.doc_index(doc_id) else {
            return;
        };
        let plotter = self.docs[i].document.job.plotter_id.clone();
        if let Some((last, _)) = self.last_machine(doc_id, &plotter)
            && self.machine_with(Some(&last), &plotter).as_ref() == Some(&last)
        {
            self.keep_on(doc_id, last);
        }
    }

    /// What counts for the open design `doc_id`: the person's pick while it
    /// fits the design, else the machine the window keeps it on.
    pub(crate) fn choice(&self, doc_id: u64, plotter_id: &str) -> Option<&MachineId> {
        let fits = |m: &&MachineId| self.machine_with(Some(*m), plotter_id).as_ref() == Some(*m);
        let picked = self.machine_picks.get(&doc_id).filter(fits);
        picked.or_else(|| self.machine_keeps.get(&doc_id).filter(fits))
    }

    /// Forgets the picks of designs that are closed.
    pub fn forget_closed_picks(&mut self) {
        let open = |id: &u64| self.docs.iter().any(|d| d.id() == *id);
        self.machine_picks.retain(|id, _| open(id));
        let open = |id: &u64| self.docs.iter().any(|d| d.id() == *id);
        self.machine_keeps.retain(|id, _| open(id));
    }

    /// The person removed `machine`: no design is picked for it.
    pub fn forget_machine(&mut self, machine: &MachineId) {
        self.machine_picks.retain(|_, m| m != machine);
        self.machine_keeps.retain(|_, m| m != machine);
    }

    /// Where the job of the open design `doc_id` goes.
    pub fn destination(&self, doc_id: u64) -> Result<Destination, CommandError> {
        let doc = &self.docs[self.doc_index(doc_id)?].document;
        let plotter_id = &doc.job.plotter_id;
        self.destination_of(self.choice(doc_id, plotter_id), plotter_id)
    }

    /// The preset the job of the active design is planned with.
    pub fn plan_plotter(&self) -> Result<PlotterProfile, CommandError> {
        Ok(self.destination(self.doc().id())?.plotter)
    }

    /// [`Session::destination`] for a document in hand: an open one of this
    /// session has its pick, any other one (an edit that is still tried
    /// out) has none.
    pub(crate) fn destination_for(&self, doc: &Document) -> Result<Destination, CommandError> {
        let open = self.docs.iter().find(|d| std::ptr::eq(&d.document, doc));
        let pick = open.and_then(|d| self.choice(d.id(), &doc.job.plotter_id));
        self.destination_of(pick, &doc.job.plotter_id)
    }

    /// Where the job of a design on the preset `plotter_id` goes with the
    /// pick `pick`.
    pub fn destination_of(
        &self,
        pick: Option<&MachineId>,
        plotter_id: &str,
    ) -> Result<Destination, CommandError> {
        let to = self.answer(pick, plotter_id);
        let machine = to.machine.and_then(|id| self.machines.get(&id)).cloned();
        Ok(Destination {
            plotter: self.plotter_on(&to.preset, machine.as_ref())?,
            machine,
        })
    }

    /// The preset `preset_id` as a job on `machine` has it, with every mat
    /// where it lies in that plotter ([`machines::lined_up_on`]): what every
    /// reader of a preset for a job calls. Without a machine only the shipped
    /// values count; a simulator then plays the machine of its plotter.
    pub fn plotter_on(
        &self,
        preset_id: &str,
        machine: Option<&Machine>,
    ) -> Result<PlotterProfile, CommandError> {
        let played = || self.machine_for(None, flatcraft_device::imitated(preset_id)?);
        let machine = machine.or_else(played);
        machines::lined_up_on(&self.profiles, preset_id, machine).map_err(profile_error)
    }

    /// The preset of the open design `doc_id` itself, for what is no job:
    /// Layout, a bridge and an export. The knife is that of the design's own
    /// preset, the mats are those of the plotter it goes to, so Layout and
    /// Prepare show the same one.
    pub fn design_plotter(&self, doc_id: u64) -> Result<PlotterProfile, CommandError> {
        let own = &self.docs[self.doc_index(doc_id)?].document.job.plotter_id;
        let mut plotter = self.plotter_on(own, None)?;
        if let Ok(to) = self.destination(doc_id) {
            plotter.media = to.plotter.media;
        }
        Ok(plotter)
    }

    /// [`Session::destination`] as part of a key, also while the preset
    /// cannot be read.
    pub fn goes_to(&self, doc_id: u64) -> Goes {
        let doc = self.doc_index(doc_id).ok().map(|i| &self.docs[i].document);
        doc.map_or_else(Goes::default, |d| {
            let pick = self.choice(doc_id, &d.job.plotter_id);
            self.answer(pick, &d.job.plotter_id)
        })
    }

    /// The person's machine whose blade and settings the job of the open
    /// design `doc_id` uses: the one it goes to, and for a simulator the one
    /// of the plotter it plays.
    pub fn values_machine(&self, doc_id: u64) -> Option<MachineId> {
        self.goes_to(doc_id).values
    }

    /// What tells the cuts of the person's `machine` with the preset
    /// `plotter` in the cut log. A simulator plays as its plotter would cut.
    /// `None` on an export: the other app sets the values.
    pub fn cuts_of(&self, plotter: &PlotterProfile, machine: Option<&MachineId>) -> Option<Here> {
        let language = match plotter.protocol {
            Protocol::Export { .. } => return None,
            Protocol::Hpgl { .. } => CutLanguage::Hpgl,
            _ => CutLanguage::Gpgl,
        };
        let id = flatcraft_device::imitated_or_self(&plotter.id);
        let mut presets: BTreeSet<String> = machines::family_root(&self.profiles, id)
            .map(|root| machines::usb_family(&self.profiles, &root))
            .into_iter()
            .flatten()
            .map(|p| p.id)
            .collect();
        presets.insert(id.to_string());
        let played = self.profiles.plotter(id);
        let transport = played.map_or_else(|_| plotter.transport.clone(), |p| p.transport);
        let file = matches!(transport, TransportSpec::File { .. });
        let model = crate::materials::material_machine_of(&self.profiles, id).unwrap_or_default();
        let others = || (self.machines.list.iter()).filter(|m| Some(&m.id) != machine);
        let twin = |m: &Machine| {
            presets.contains(&m.profile_id)
                || (!model.is_empty()
                    && self.profiles.plotter(&m.profile_id).is_ok_and(|p| {
                        p.material_machine.as_ref() == Some(&model)
                            && matches!(p.transport, TransportSpec::File { .. }) == file
                    }))
        };
        Some(Here {
            others: others().map(|m| m.id.clone()).collect(),
            twin: others().any(twin),
            machine: machine.cloned(),
            presets,
            model,
            language,
            file,
            speed: plotter.speed_range,
            force: plotter.force_range,
            passes: plotter.passes_range,
        })
    }

    /// The last good cut of the active step's material on the machine the job
    /// of the open design `doc_id` goes to ([`CutLog::last_good_for`]): the
    /// step `job.set_overrides` changes, too.
    ///
    /// [`CutLog::last_good_for`]: crate::cutlog::CutLog::last_good_for
    pub fn last_good_cut(&self, doc_id: u64) -> Option<CutEntry> {
        let doc = &self.docs[self.doc_index(doc_id).ok()?].document;
        let step = doc.job.step(doc.active_step())?;
        let to = self.destination(doc_id).ok()?;
        let here = self.cuts_of(&to.plotter, self.values_machine(doc_id).as_ref())?;
        let material = self.resolve_material(step, &to.plotter, here.machine.as_ref());
        let intent = material.ok().map(|m| m.cut_intent);
        self.cut_log().last_good_for(step, &here, intent).cloned()
    }

    /// [`Session::last_good_cut`] as the troubleshooter shows it.
    pub fn last_good(&self, doc_id: u64) -> Option<LastGood> {
        let cut = self.last_good_cut(doc_id)?;
        let doc = &self.docs[self.doc_index(doc_id).ok()?].document;
        let step = doc.job.step(doc.active_step())?;
        let to = self.destination(doc_id).ok()?;
        let machine = self.values_machine(doc_id);
        Some(self.last_good_of(&cut, step, &to.plotter, machine.as_ref()))
    }

    /// The good cut `cut` for `step`, which goes to `plotter` and `machine`:
    /// with the name of its blade, and of that of the step when it is another
    /// one.
    pub fn last_good_of(
        &self,
        cut: &CutEntry,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> LastGood {
        let mut good = LastGood::of(cut);
        if let Some(was) = &cut.blade {
            let from = cut.machine_id.as_ref();
            good.blade = Some(self.blade_name(from, was));
            let now = self.blade_of_cut(step, plotter, machine);
            let two = now.and_then(|now| self.two_blades((from, was), (machine, &now)));
            if let Some((was, now)) = two {
                good.blade = Some(was);
                good.step_blade = Some(now);
            }
        }
        good
    }

    /// The machine a design on `plotter_id` goes to with the pick `pick`.
    pub fn machine_with(&self, pick: Option<&MachineId>, plotter_id: &str) -> Option<MachineId> {
        self.answer(pick, plotter_id).machine
    }

    /// Names in an agent's reply where a job goes: `plotter_id`, the preset
    /// it is planned with, `machine_id` and `machine`, its name; both null
    /// for a simulator and a preset no machine uses.
    pub(crate) fn name_place(&self, reply: &mut serde_json::Value, goes: &Goes) {
        let machine = goes.machine.as_ref().and_then(|id| self.machines.get(id));
        reply["plotter_id"] = serde_json::json!(goes.preset);
        reply["machine_id"] = serde_json::json!(goes.machine);
        reply["machine"] = serde_json::json!(machine.map(|m| &m.name));
    }

    /// Every pick of the person, by the design's id.
    pub fn machine_picks(&self) -> &HashMap<u64, MachineId> {
        &self.machine_picks
    }

    fn answer(&self, pick: Option<&MachineId>, plotter_id: &str) -> Goes {
        let mut memo = self.goes.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (profiles, developer) = (self.profiles.revision(), self.prefs.developer);
        if !memo.as_ref().is_some_and(|a| {
            a.profiles == profiles && a.developer == developer && a.machines == self.machines
        }) {
            *memo = Some(Answers {
                profiles,
                developer,
                machines: self.machines.clone(),
                found: HashMap::new(),
            });
        }
        let found = &mut memo.as_mut().expect("just made").found;
        found
            .entry((plotter_id.to_string(), pick.cloned()))
            .or_insert_with(|| {
                let machine = self.machine_for(pick, plotter_id);
                let preset =
                    crate::jobs::send::plan_profile_id(&self.profiles, machine, plotter_id);
                let played = flatcraft_device::imitated(plotter_id);
                let played = played.and_then(|p| self.machine_for(None, p));
                let values = machine.or(played).map(|m| m.id.clone());
                let limits = self.profiles.plotter(preset).ok();
                Goes {
                    limits: limits.map(|p| Limits::of(&p)),
                    machine: machine.map(|m| m.id.clone()),
                    preset: preset.to_string(),
                    blade: values.as_ref().and_then(|id| self.blade_in(id)),
                    values,
                }
            })
            .clone()
    }

    /// The person's machine for a design on `plotter_id`. A test machine
    /// counts only while the developer switch is on.
    fn machine_for(&self, pick: Option<&MachineId>, plotter_id: &str) -> Option<&Machine> {
        let own = self.profiles.plotter(plotter_id).ok();
        if own.is_some_and(|p| p.transport == TransportSpec::Simulator) {
            return None;
        }
        self.machines
            .for_design(&self.profiles, pick, plotter_id)
            .filter(|m| {
                self.prefs.developer
                    || (self.profiles.plotter(&m.profile_id))
                        .is_ok_and(|p| machines::kind(&p) != MachineKind::Test)
            })
    }
}
