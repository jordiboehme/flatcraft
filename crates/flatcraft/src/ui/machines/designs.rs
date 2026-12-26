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
use flatcraft_engine::in_use::{Instead, LeftOut};
use flatcraft_engine::machines::{self, MachineId, MachineKind, Machines};
use flatcraft_engine::session::Session;

use crate::ui::{FlatCraftApp, Toast, lock};

/// The notice of a design whose machine cannot take it any more.
pub fn goes_elsewhere(design: &str, machine: &str, old: &str) -> String {
    format!("{design} goes to {machine} now. It cannot go to {old} any more.")
}

/// The notice when an Undo leaves a design on `machine`, as its old one is
/// gone and this one cannot take its old preset.
pub fn stays_on(design: &str, machine: &str, old: &str) -> String {
    format!("{design} stays on {machine}. {old} is gone.")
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
    /// The notices that say where designs go: the toast and its designs.
    told: Vec<(u64, Vec<u64>)>,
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
    /// The machine's name.
    pub name: Option<String>,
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

/// The notice when an Undo or a Redo left the values out that were chosen
/// for another blade or machine.
pub fn values_left_out(design: &str, old: &str) -> String {
    format!(
        "{design} cuts with the values of its material now. What you had set was for the blade that was in {old}."
    )
}

/// The notice for exactly what was left out: [`values_left_out`], and by name
/// while the design keeps other values of its own. A picked pen draws with
/// its own values then, not with those of the material.
fn left_out_text(design: &str, left: &LeftOut) -> String {
    let what = match left.values.as_slice() {
        [one] if left.others => (*one).to_string(),
        [all @ .., last] if left.others => format!("{} and {last}", all.join(", ")),
        _ => "values".to_string(),
    };
    let pen = left.instead == Instead::Pen;
    let now = match left.instead {
        Instead::Material => format!("{design} cuts with the {what} of its material now"),
        Instead::Pen => format!("{design} draws with the {what} of its pen now"),
        Instead::Both => format!("{design} takes the {what} of its pen and its material now"),
    };
    match &left.from {
        Some(on) if left.not_allowed && pen => {
            format!("{now}, as far as the plotter preset of {on} allows.")
        }
        Some(on) if left.not_allowed => {
            format!("{now}. The plotter preset of {on} does not allow what you had set.")
        }
        Some(old) if !left.others => values_left_out(design, old),
        Some(old) if pen => format!("{now}. What you had set was for {old}."),
        Some(old) => {
            format!("{now}. What you had set was for the blade that was in {old}.")
        }
        None => format!("{now}."),
    }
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
        let left_out;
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
            left_out = s.take_left_out();
            if same && left_out.is_empty() {
                s.note_in_use();
                return;
            }
            let mut designs = HashMap::new();
            let open: Vec<(u64, String, bool, bool)> = (s.docs.iter())
                .map(|d| {
                    let plotter = d.document.job.plotter_id.clone();
                    (d.id(), plotter, d.came_by_history(), !d.is_pristine())
                })
                .collect();
            let name = |s: &Session, id: &MachineId| s.machines.get(id).map(|m| m.name.clone());
            for (doc, plotter, history, touched) in open {
                let mut now = s.goes_to(doc).machine;
                let before = kept.designs.remove(&doc);
                let same = before.as_ref().is_some_and(|b| b.plotter == plotter);
                // Which machine it should stay on, or take again: the one it
                // had, and after an Undo or a change to another model the
                // last one it had for this model. A new preset of the same
                // model counts as asked for.
                let had = match &before {
                    Some(b) if same => b.machine.clone(),
                    Some(b)
                        if history || s.plotter_model(&b.plotter) != s.plotter_model(&plotter) =>
                    {
                        s.last_machine(doc, &plotter)
                    }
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
                if let Some(id) = &now {
                    s.went_to(doc, id);
                }
                let machine = now.and_then(|id| name(&s, &id).map(|n| (id, n)));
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
            s.note_in_use();
        }
        for (doc, left) in left_out {
            let text = left_out_text(&self.doc_name(doc), &left);
            self.toast(Toast::info(text));
        }
        // An older notice about designs that go somewhere else again now is
        // no longer true.
        let moved: Vec<u64> = notes.iter().flat_map(|n| n.2.iter().copied()).collect();
        let mut told = std::mem::take(&mut self.ui.manage.kept.told);
        told.retain(|(toast, docs)| {
            let past = docs.iter().all(|d| moved.contains(d));
            if past {
                self.ui.toasts.retain(|t| t.id != *toast);
            }
            !past && self.ui.toasts.iter().any(|t| t.id == *toast)
        });
        for (machine, old, docs) in notes {
            let text = match docs.as_slice() {
                [doc] => goes_elsewhere(&self.doc_name(*doc), &machine, &old),
                _ => go_elsewhere(docs.len(), &machine, &old),
            };
            let toast = Toast::warning(text).sticky();
            told.push((toast.id, docs));
            self.toast(toast);
        }
        self.ui.manage.kept.told = told;
    }

    /// The job of the open design `doc` now, and the machine it goes to.
    pub(crate) fn design_job(&self, doc: u64) -> Option<DesignJob> {
        let s = lock(&self.session);
        let i = s.doc_index(doc).ok()?;
        let job = s.docs[i].document.job.clone();
        let machine = s.goes_to(doc).machine;
        let name = machine.as_ref().and_then(|id| s.machines.get(id));
        let name = name.map(|m| m.name.clone());
        Some(DesignJob { machine, name, job })
    }
}
