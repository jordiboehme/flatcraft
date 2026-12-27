//! Putting a design on the list: a copy of the open design, narrowed to
//! what is cut of it, with its name, size and picture.
//!
//! [`snapshot`] takes what it needs from the session and is cheap;
//! [`Taken::finish`] does the slow work without it, and [`put`] also
//! writes the entry, holding the session lock only to look at the list and
//! to change it. It opens, queues and sends nothing.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flatcraft_core::document::{Document, Object, ObjectId, StepView};
use flatcraft_device::PlotterProfile;

use super::{Entry, EntryId};
use crate::cutgeom::{CutGeometry, Knife};
use crate::session::{CommandError, Session};

/// The most entries [`put`] fills the list to. A folder that holds more is
/// shown whole.
pub const FULL_AT: usize = 200;

pub const NOTHING_CUT: &str =
    "Nothing here would be cut, so there is nothing to put on the cut list.";
pub const TESTS_STAY: &str = "Test patterns belong to their project. Cut them from Prepare.";
pub const FULL: &str = "The cut list is full. Remove designs you no longer need in Jobs.";

/// Why the design `doc_id`, or `only` these objects of it, cannot go on the
/// list; `None` when it can. Cheap enough to dim a menu item with.
pub fn why_not(
    s: &Session,
    doc_id: u64,
    only: Option<&BTreeSet<ObjectId>>,
) -> Option<&'static str> {
    let doc = &s.docs[s.doc_index(doc_id).ok()?].document;
    let cut = would_be_cut(doc, only);
    if cut.iter().any(|o| o.test_pattern.is_some()) {
        Some(TESTS_STAY)
    } else if cut.is_empty() {
        Some(NOTHING_CUT)
    } else if s.cut_list.entries().len() >= FULL_AT {
        Some(FULL)
    } else {
        None
    }
}

/// The objects an entry of `doc` would cut. A selection cuts a test again
/// that was cut on its own before, as "Send selected only" does; the whole
/// design leaves it out, as Send does.
fn would_be_cut<'a>(doc: &'a Document, only: Option<&BTreeSet<ObjectId>>) -> Vec<&'a Object> {
    let chosen = only.map(|ids| crate::job::with_linked(doc, ids));
    let left = crate::offset::links::left_out(doc);
    doc.objects
        .iter()
        .filter(|o| o.bridge.is_none())
        .filter(|o| match &chosen {
            Some(chosen) => chosen.contains(&o.id) && crate::offset::links::is_cut_or_was(o, &left),
            None => crate::offset::links::is_cut(o, &left),
        })
        .collect()
}

/// A design as it was at the click, not yet narrowed.
pub struct Taken {
    document: Document,
    only: Option<BTreeSet<ObjectId>>,
    /// The preset the machine would cut it with; `None` when it is not
    /// known here, and then the entry has no picture.
    plotter: Option<PlotterProfile>,
    seed: Option<Arc<CutGeometry>>,
    mat_light: [u8; 3],
    machine: Option<(crate::machines::MachineId, String)>,
    /// The name of the one selected object or group.
    selected: Option<String>,
    file: Option<String>,
    tab: String,
}

/// Takes the open design `doc_id`, or `only` these objects of it, for the
/// machine `machine`, else the one picked for the design, else none.
/// Refused with [`why_not`].
pub fn snapshot(
    s: &Session,
    doc_id: u64,
    only: Option<BTreeSet<ObjectId>>,
    machine: Option<&str>,
) -> Result<Taken, CommandError> {
    let st = &s.docs[s.doc_index(doc_id)?];
    if let Some(why) = why_not(s, doc_id, only.as_ref()) {
        return Err(CommandError::Refused(why.into()));
    }
    let doc = &st.document;
    let plotter_id = &doc.job.plotter_id;
    let machine = match machine {
        Some(id) => Some(
            s.machines
                .get(&crate::machines::MachineId(id.into()))
                .ok_or_else(|| crate::jobs::send::unknown_machine(id))?,
        ),
        None => s
            .choice(doc_id, plotter_id)
            .and_then(|id| s.machines.get(id)),
    };
    let planned = crate::jobs::send::plan_profile_id(&s.profiles, machine, plotter_id);
    Ok(Taken {
        plotter: s.profiles.plotter(planned).ok(),
        seed: st.cached_cut_geometry(),
        mat_light: s.prefs.mat_color_light,
        machine: machine.map(|m| (m.id.clone(), m.name.clone())),
        selected: only.as_ref().and_then(|ids| name_of_one(doc, ids)),
        file: st
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned()),
        tab: crate::recovery::UNTITLED.into(),
        document: doc.clone(),
        only,
    })
}

/// The name of the one object, or of the one group, that `ids` are.
fn name_of_one(doc: &Document, ids: &BTreeSet<ObjectId>) -> Option<String> {
    let tree = doc.tree();
    let wanted: Vec<ObjectId> = ids.iter().copied().collect();
    let objects: BTreeSet<ObjectId> = tree.expand(&wanted).into_iter().collect();
    if let [one] = Vec::from_iter(&objects)[..] {
        return doc.get(*one).map(|o| o.name.clone());
    }
    doc.groups
        .iter()
        .find(|g| BTreeSet::from_iter(tree.leaves_of(g.id)) == objects)
        .map(|g| g.name.clone())
}

impl Taken {
    /// The name the window's tab shows, for a design without a file.
    pub fn in_tab(mut self, name: &str) -> Self {
        self.tab = name.into();
        self
    }

    /// The entry, its design and its picture (empty when none can be
    /// drawn). Slow: call it without the session lock.
    pub fn finish(self) -> Result<(Entry, Document, Vec<u8>), CommandError> {
        let knife = self
            .plotter
            .as_ref()
            .map(crate::commands::knife_of_plotter)
            .unwrap_or_default();
        let mut design = self.document;
        narrow(&mut design, self.only.as_ref(), knife, self.seed)?;
        let cut: Vec<ObjectId> = design
            .objects
            .iter()
            .filter(|o| o.bridge.is_none())
            .map(|o| o.id)
            .collect();
        let size = crate::commands::common_box(&design, &cut, knife)
            .map_or((0.0, 0.0), |b| (b.width(), b.height()));
        let picture = self.plotter.and_then(|plotter| {
            let lines = crate::preview::document_cut_geometry(&plotter, &design, None);
            crate::preview::render_job_png(
                &plotter,
                &design,
                &lines,
                crate::jobs::freeze::THUMBNAIL_PX,
                self.mat_light,
                None,
            )
            .ok()
        });
        let name = [self.selected, self.file]
            .into_iter()
            .flatten()
            .find(|n| !n.trim().is_empty())
            .unwrap_or(self.tab);
        let (machine, machine_name) = self.machine.unzip();
        let entry = Entry {
            id: EntryId::generate(),
            name: crate::job::display_name(&name),
            date: crate::cutlog::now(),
            machine,
            machine_name: machine_name.unwrap_or_default(),
            job: design.job.clone(),
            size_mm: size,
            count: 1,
            left: None,
        };
        Ok((entry, design, picture.unwrap_or_default()))
    }
}

/// Narrows `doc`, or `only` these objects of it, to what is cut: as a
/// one-off send does ([`crate::job::restrict`]), then without the objects,
/// bridges and steps that cut nothing, and with every Auto-arrange and
/// Auto-copy group made a normal one. What stays lies and cuts as it did.
/// Description, notes and hidden hints go.
pub(crate) fn narrow(
    doc: &mut Document,
    only: Option<&BTreeSet<ObjectId>>,
    knife: Knife,
    seed: Option<Arc<CutGeometry>>,
) -> Result<(), CommandError> {
    let all;
    let ids = match only {
        Some(ids) => ids,
        None => {
            // [`crate::job::restrict`] would cut them again.
            doc.objects.retain(|o| !o.cut_alone);
            all = doc.objects.iter().map(|o| o.id).collect();
            &all
        }
    };
    crate::job::restrict(doc, ids, knife, seed.clone())?;

    // Before the groups become plain, which would cut their overflow again.
    let left = crate::offset::links::left_out(doc);
    doc.objects
        .retain(|o| o.bridge.is_some() || crate::offset::links::is_cut(o, &left));
    unlink_from_the_gone(doc);
    // A bridge holds objects of its own step only.
    if doc.objects.iter().any(|o| o.bridge.is_some()) {
        let cut = crate::commands::bridge::bridged_cut(doc, knife, seed);
        let idle: BTreeSet<ObjectId> = doc
            .objects
            .iter()
            .filter(|o| o.bridge.is_some())
            .map(|o| o.id)
            .filter(|id| {
                let hosts = cut
                    .bridges
                    .as_ref()
                    .map_or_else(Vec::new, |l| l.hosts_of(*id));
                crate::commands::bridge::own_step(doc, *id, hosts).is_empty()
            })
            .collect();
        doc.objects.retain(|o| !idle.contains(&o.id));
    }
    let auto: Vec<ObjectId> = doc
        .groups
        .iter()
        .filter(|g| g.auto_arrange.is_some())
        .map(|g| g.id)
        .collect();
    for g in auto {
        crate::auto_group::make_plain(doc, g);
    }
    doc.normalize_groups();
    crate::projection::unlink_lost_groups(doc);

    let left = crate::offset::links::left_out(doc);
    let steps: Vec<_> = doc
        .job
        .steps
        .iter()
        .filter(|step| crate::jobs::freeze::holds_a_cut(doc, &left, step))
        .cloned()
        .collect();
    doc.job.steps = steps;
    doc.step_view = StepView {
        active: doc.job.primary().id,
        hidden: Default::default(),
    };
    doc.description.clear();
    doc.notes.clear();
    doc.ignored_pairs.clear();
    doc.ignored_groups.clear();
    doc.hidden_issues.clear();
    Ok(())
}

/// Makes plain every linked outline that lost a source and every copy in
/// another step that lost its original: built or followed again, it would
/// change its shape.
fn unlink_from_the_gone(doc: &mut Document) {
    let there: BTreeSet<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
    for i in 0..doc.objects.len() {
        let o = &mut doc.objects[i];
        if o.offset
            .as_ref()
            .is_some_and(|f| f.sources.iter().any(|s| !there.contains(&s.object)))
        {
            o.offset = None;
            crate::offset::object::rebase(o);
        }
        if o.projection.is_some_and(|p| !there.contains(&p.source)) {
            let id = o.id;
            crate::projection::make_plain(doc, id);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Finishes `taken`, writes it and puts it on top of the list of `session`,
/// the real one and never a scratch one. Refused with [`FULL`]. Call it
/// without the session lock; it is held only to look at the list and to
/// change it.
pub fn put(session: &Mutex<Session>, taken: Taken) -> Result<Entry, CommandError> {
    let (entry, design, picture) = taken.finish()?;
    let (config_dir, gate) = {
        let s = lock(session);
        (s.cut_list.config_dir.clone(), Arc::clone(&s.cut_list.gate))
    };
    // One at a time, so that two cannot both take the last place.
    let _one = lock(&gate);
    if lock(session).cut_list.entries().len() >= FULL_AT {
        return Err(CommandError::Refused(FULL.into()));
    }
    let entry = super::written(&config_dir, entry, &design, &picture).map_err(|e| {
        CommandError::Failed(format!("The design could not be put on the cut list. {e}"))
    })?;
    lock(session).cut_list.hold(entry.clone());
    Ok(entry)
}
