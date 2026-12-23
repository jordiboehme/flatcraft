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

/// The machine a design on `plotter` goes to in the session `s`, with the
/// pick of the person.
fn machine_of<'a>(
    s: &'a Session,
    pick: Option<&MachineId>,
    plotter: &str,
) -> Option<&'a machines::Machine> {
    s.machines.for_design(&s.profiles, pick, plotter)
}

impl FlatCraftApp {
    /// Keeps every open design on the machine it went to at the last look,
    /// with a pick of its own when another machine would win it now. A new
    /// preset of the design and a pick of the person count as asked for.
    /// When the machine is gone or no longer of the design's model, a
    /// notice says where the design goes. Every frame calls it, and so does
    /// everything that reads or changes where a design goes. Never call it
    /// while holding the session lock.
    pub(crate) fn keep_designs(&mut self) {
        // The designs of each way from one machine to another.
        let mut notes: Vec<(String, String, Vec<u64>)> = Vec::new();
        {
            let s = lock(&self.session);
            let picks = &mut self.ui.cut.machine_pick;
            let kept = &mut self.ui.manage.kept;
            let same = kept.from.as_ref().is_some_and(|k| {
                k.profiles == s.profiles.revision()
                    && k.machines == s.machines
                    && &k.picks == picks
                    && k.designs.len() == s.docs.len()
                    && (k.designs.iter().zip(&s.docs))
                        .all(|((id, p), d)| *id == d.id() && *p == d.document.job.plotter_id)
            });
            if same {
                return;
            }
            let mut designs = HashMap::new();
            for d in &s.docs {
                let (doc, plotter) = (d.id(), &d.document.job.plotter_id);
                let mut now = machine_of(&s, picks.get(&doc), plotter);
                let before = kept.designs.remove(&doc);
                if let Some(Went {
                    plotter: was,
                    machine: Some((old, old_name)),
                }) = before
                    && was == *plotter
                    && now.is_none_or(|m| m.id != old)
                    && now.is_none_or(|m| picks.get(&doc) != Some(&m.id))
                {
                    let back = machine_of(&s, Some(&old), plotter).filter(|m| m.id == old);
                    if back.is_some() {
                        now = back;
                        picks.insert(doc, old);
                    } else if let Some(m) = now
                        // A new design nobody touched is not worth a word.
                        && !d.is_pristine()
                        && let Ok(p) = s.profiles.plotter(&m.profile_id)
                        && machines::kind(&p) == MachineKind::Usb
                    {
                        match notes.iter_mut().find(|n| n.0 == m.name && n.1 == old_name) {
                            Some(n) => n.2.push(doc),
                            None => notes.push((m.name.clone(), old_name, vec![doc])),
                        }
                    }
                }
                designs.insert(
                    doc,
                    Went {
                        plotter: plotter.clone(),
                        machine: now.map(|m| (m.id.clone(), m.name.clone())),
                    },
                );
            }
            kept.designs = designs;
            kept.from = Some(From {
                profiles: s.profiles.revision(),
                machines: s.machines.clone(),
                designs: (s.docs.iter())
                    .map(|d| (d.id(), d.document.job.plotter_id.clone()))
                    .collect(),
                picks: picks.clone(),
            });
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
        let pick = self.ui.cut.machine_pick.get(&doc);
        let machine = machine_of(&s, pick, &job.plotter_id).map(|m| m.id.clone());
        Some(DesignJob { machine, job })
    }
}
