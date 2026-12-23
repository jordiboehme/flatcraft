//! Which machine the job of each open design goes to, and that it stays
//! there.
//!
//! A design names a plotter model, not a machine. Without a pick of the
//! person it goes to a machine on its preset, else to one of the model, the
//! one used last first. So a machine that gets another preset, is added or
//! cuts a job can win designs of another one, and the knife would move on a
//! plotter nobody chose. [`FlatCraftApp::keep_designs`] keeps what each
//! design had, whoever changed the machines: this window, the runner or
//! another FlatCraft.

use std::collections::HashMap;

use flatcraft_core::document::JobSettings;
use flatcraft_engine::machines::{self, MachineId, MachineKind, Machines};
use flatcraft_engine::session::Session;

use crate::ui::toasts::BladeIn;
use crate::ui::{FlatCraftApp, Toast, lock};

/// The notice of a design whose machine cannot take it any more.
pub fn goes_elsewhere(design: &str, machine: &str, old: &str) -> String {
    format!("{design} goes to {machine} now. It cannot go to {old} any more.")
}

/// [`goes_elsewhere`] for `n` designs, two or more.
pub fn go_elsewhere(n: usize, machine: &str, old: &str) -> String {
    format!("{n} designs go to {machine} now. They cannot go to {old} any more.")
}

/// Where each open design went at the last look, and what that was read
/// from: nothing is worked out while it is the same.
#[derive(Debug, Default)]
pub(crate) struct Kept {
    from: Option<From>,
    designs: HashMap<u64, Went>,
    /// The last machine of each open design for each plotter model.
    last: HashMap<u64, Vec<Last>>,
}

#[derive(Debug, PartialEq)]
struct From {
    profiles: u64,
    machines: Machines,
    /// The open designs with their presets.
    designs: Vec<(u64, String)>,
    picks: HashMap<u64, MachineId>,
}

#[derive(Debug)]
struct Went {
    plotter: String,
    /// The machine with its name.
    machine: Option<(MachineId, String)>,
}

/// The job of a design and its machine at one moment.
#[derive(Debug, Clone, PartialEq)]
pub struct DesignJob {
    pub machine: Option<MachineId>,
    pub job: JobSettings,
}

/// What a change of a machine's preset did to the design `doc`, for its
/// Undo.
#[derive(Debug, Clone, PartialEq)]
pub struct DesignChange {
    pub doc: u64,
    pub before: DesignJob,
    pub after: DesignJob,
}

/// A machine a design went to, while it was for the plotter model `model`.
#[derive(Debug)]
struct Last {
    model: String,
    machine: MachineId,
    name: String,
    /// The blade that was in it.
    blade: Option<BladeIn>,
}

/// The plotter model of the preset `plotter`: a design that comes back to it
/// takes its machine again.
fn model_of(s: &Session, plotter: &str) -> String {
    machines::family_root(&s.profiles, plotter).unwrap_or_else(|| plotter.to_string())
}

/// The blade in machine `id`.
pub(crate) fn blade_in(s: &Session, id: &MachineId) -> Option<BladeIn> {
    s.machines.get(id).map(|m| BladeIn {
        id: m.blade.clone(),
        new_at: m.new_blade_at.clone(),
    })
}

/// The notice when an Undo or a Redo left the values out that were chosen
/// for another blade or machine.
pub fn values_left_out(design: &str, old: &str) -> String {
    format!(
        "{design} cuts with the values of its material now. What you had set was for the blade that was in {old}."
    )
}

impl FlatCraftApp {
    /// Keeps every open design on the machine it went to at the last look,
    /// with a pick of its own when another machine would win it now. A new
    /// preset of the design and a pick of the person count as asked for.
    /// When the machine is gone or no longer of the design's model, a
    /// notice says where the design goes. It is never a pick of the person
    /// ([`Session::keep_on`]). Every frame calls it, and so does
    /// everything that reads or changes where a design goes. Never call it
    /// while holding the session lock.
    pub(crate) fn keep_designs(&mut self) {
        // The designs of each way from one machine to another.
        let mut notes: Vec<(String, String, Vec<u64>)> = Vec::new();
        let mut left_out = Vec::new();
        {
            let mut s = lock(&self.session);
            let kept = &mut self.ui.manage.kept;
            let same = kept.from.as_ref().is_some_and(|k| {
                k.profiles == s.profiles.revision()
                    && k.machines == s.machines
                    && &k.picks == s.machine_picks()
                    && k.designs.len() == s.docs.len()
                    && (k.designs.iter().zip(&s.docs))
                        .all(|((id, p), d)| *id == d.id() && *p == d.document.job.plotter_id)
            });
            if same {
                return;
            }
            let mut designs = HashMap::new();
            let open: Vec<(u64, String, bool, bool)> = (s.docs.iter())
                .map(|d| {
                    let plotter = d.document.job.plotter_id.clone();
                    (d.id(), plotter, d.came_by_history(), !d.is_pristine())
                })
                .collect();
            kept.last.retain(|d, _| open.iter().any(|(id, ..)| id == d));
            let name = |s: &Session, id: &MachineId| s.machines.get(id).map(|m| m.name.clone());
            for (doc, plotter, history, touched) in open {
                let mut now = s.goes_to(doc).machine;
                let before = kept.designs.remove(&doc);
                let last = kept.last.entry(doc).or_default();
                let model = model_of(&s, &plotter);
                let same = before.as_ref().is_some_and(|b| b.plotter == plotter);
                // Which machine it should stay on, or take again: the one it
                // had, and after an Undo or a change to another model the
                // last one it had for this model. A new preset of the same
                // model counts as asked for.
                let had = match &before {
                    Some(b) if same => b.machine.clone(),
                    Some(b) if history || model_of(&s, &b.plotter) != model => last
                        .iter()
                        .find(|l| l.model == model)
                        .map(|l| (l.machine.clone(), l.name.clone())),
                    _ => None,
                };
                // A pick that counts is the person's.
                let picked = now.is_some() && s.machine_pick(doc) == now.as_ref();
                if let Some((old, old_name)) = had
                    && !picked
                    && now.as_ref() != Some(&old)
                {
                    if s.machine_with(Some(&old), &plotter).as_ref() == Some(&old) {
                        s.keep_on(doc, old.clone());
                        now = Some(old);
                    } else if let Some(m) = now.as_ref().and_then(|id| s.machines.get(id))
                        // A new design nobody touched is not worth a word.
                        && touched
                        && let Ok(p) = s.profiles.plotter(&m.profile_id)
                        && machines::kind(&p) == MachineKind::Usb
                    {
                        match notes.iter_mut().find(|n| n.0 == m.name && n.1 == old_name) {
                            Some(n) => n.2.push(doc),
                            None => notes.push((m.name.clone(), old_name, vec![doc])),
                        }
                    }
                }
                // An Undo brings back the speed, force and passes of then. They
                // hold only for the machine and the blade of then.
                if history
                    && !same
                    && let Some(was) = last.iter().find(|l| l.model == model)
                    && (now.as_ref() != Some(&was.machine)
                        || blade_in(&s, &was.machine) != was.blade)
                    && s.leave_out_put_back(doc)
                {
                    left_out.push((doc, was.name.clone()));
                }
                let machine = now.and_then(|id| name(&s, &id).map(|n| (id, n)));
                if let Some((id, name)) = &machine {
                    last.retain(|l| l.model != model);
                    last.push(Last {
                        model,
                        machine: id.clone(),
                        name: name.clone(),
                        blade: blade_in(&s, id),
                    });
                }
                designs.insert(doc, Went { plotter, machine });
            }
            kept.designs = designs;
            kept.from = Some(From {
                profiles: s.profiles.revision(),
                machines: s.machines.clone(),
                designs: (s.docs.iter())
                    .map(|d| (d.id(), d.document.job.plotter_id.clone()))
                    .collect(),
                picks: s.machine_picks().clone(),
            });
        }
        for (doc, old) in left_out {
            let text = values_left_out(&self.doc_name(doc), &old);
            self.toast(Toast::info(text));
        }
        for (machine, old, docs) in notes {
            let text = match docs.as_slice() {
                [doc] => goes_elsewhere(&self.doc_name(*doc), &machine, &old),
                _ => go_elsewhere(docs.len(), &machine, &old),
            };
            self.toast(Toast::warning(text).sticky());
        }
    }

    /// The job of the open design `doc` now, and the machine it goes to.
    pub(crate) fn design_job(&self, doc: u64) -> Option<DesignJob> {
        let s = lock(&self.session);
        let i = s.doc_index(doc).ok()?;
        let job = s.docs[i].document.job.clone();
        let machine = s.goes_to(doc).machine;
        Some(DesignJob { machine, job })
    }
}
