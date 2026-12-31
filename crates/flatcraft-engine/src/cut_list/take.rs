//! Putting a design on the list: a copy of the open design, narrowed to
//! what has a say in its cut, with its name, size and picture.
//!
//! [`snapshot`] takes what it needs from the session and is cheap;
//! [`Taken::finish`] does the slow work without it, and [`put`] also
//! writes the entry, holding the session lock only to look at the list and
//! to change it. It opens, queues and sends nothing.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use flatcraft_core::document::{CutMode, Document, Object, ObjectId, StepId, StepView};
use flatcraft_device::PlotterProfile;

use super::{Entry, EntryId, lock};
use crate::cutgeom::{CutGeometry, Knife};
use crate::cutlog::CutEntry;
use crate::jobs::{FrozenJob, stored};
use crate::session::{CommandError, DocState, Session};

/// The most entries [`put`] fills the list to. A folder that holds more is
/// shown whole.
pub const FULL_AT: usize = 200;

pub const NOTHING_CUT: &str =
    "Nothing here would be cut, so there is nothing to put on the cut list.";
pub const TESTS_STAY: &str = "Test patterns belong to their project. Cut them from Prepare.";
/// In front of what the disk says when [`put`] cannot write an entry.
pub const NOT_WRITTEN: &str = "The design could not be put on the cut list. ";
pub const FULL: &str = "The cut list is full. Remove designs you no longer need in Jobs.";
pub const OUTLINE_WAITS: &str = "An object of an outline here doesn't fit its Auto-arrange group. Make the frame bigger, or take it out of the group.";

/// Why the design `doc_id`, or `only` these objects of it, cannot go on the
/// list; `None` when it can. Cheap enough to dim a menu item with.
pub fn why_not(
    s: &Session,
    doc_id: u64,
    only: Option<&BTreeSet<ObjectId>>,
) -> Option<&'static str> {
    let doc = &s.docs[s.doc_index(doc_id).ok()?].document;
    let (among, cut) = chosen(doc, only);
    if cuts_a_test(doc, &cut) {
        Some(TESTS_STAY)
    } else if cut.is_empty() {
        Some(NOTHING_CUT)
    } else if an_outline_waits(doc, &kept(doc, &among, &cut)) {
        Some(OUTLINE_WAITS)
    } else if s.cut_list.entries().len() >= FULL_AT {
        Some(FULL)
    } else {
        None
    }
}

/// The objects of `doc`, or `only` these and what is joined to them, and
/// those of them an entry would cut.
fn chosen(
    doc: &Document,
    only: Option<&BTreeSet<ObjectId>>,
) -> (BTreeSet<ObjectId>, BTreeSet<ObjectId>) {
    let among = match only {
        Some(ids) => crate::job::with_linked(doc, ids),
        None => doc.objects.iter().map(|o| o.id).collect(),
    };
    let cut = would_be_cut(doc, &among, only.is_some());
    (among, cut)
}

/// Whether a test pattern is among the objects `cut`: then the design stays
/// off the list ([`TESTS_STAY`]).
fn cuts_a_test(doc: &Document, cut: &BTreeSet<ObjectId>) -> bool {
    let tested = |o: &Object| o.test_pattern.is_some() && cut.contains(&o.id);
    doc.objects.iter().any(tested)
}

/// The objects an entry of `doc` would cut, of those in `among`. A
/// selection cuts a test again that was cut on its own before, as "Send
/// selected only" does; the whole design leaves it out, as Send does.
fn would_be_cut(doc: &Document, among: &BTreeSet<ObjectId>, selection: bool) -> BTreeSet<ObjectId> {
    let left = crate::offset::links::left_out(doc);
    doc.objects
        .iter()
        .filter(|o| o.bridge.is_none() && among.contains(&o.id))
        .filter(|o| {
            if selection {
                crate::offset::links::is_cut_or_was(o, &left)
            } else {
                crate::offset::links::is_cut(o, &left)
            }
        })
        .map(|o| o.id)
        .collect()
}

/// What of `among` an entry keeps: what is cut (`cut`), every shown object
/// of a step where one of those is in Visible outline, since it may cover
/// it, and the sources of the linked outlines among these. Which shape
/// covers which is only known where the job lays them, after mirroring and
/// turning, so no geometry is asked.
fn kept(
    doc: &Document,
    among: &BTreeSet<ObjectId>,
    cut: &BTreeSet<ObjectId>,
) -> BTreeSet<ObjectId> {
    let covered: BTreeSet<StepId> = doc
        .objects
        .iter()
        .filter(|o| cut.contains(&o.id) && o.cut.mode == CutMode::VisibleOutline)
        .map(|o| o.step)
        .collect();
    let mut keep = cut.clone();
    keep.extend(
        doc.objects
            .iter()
            .filter(|o| {
                o.bridge.is_none()
                    && o.visible
                    && among.contains(&o.id)
                    && covered.contains(&o.step)
            })
            .map(|o| o.id),
    );
    let sources: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| keep.contains(&o.id))
        .flat_map(|o| crate::offset::links::sources_of(doc, o))
        .map(|source| source.id)
        .collect();
    keep.extend(sources);
    keep
}

/// Whether a linked outline in `keep` has a source that does not fit its
/// Auto-arrange group. The entry's groups are plain, so the outline would
/// wrap it where it waits, or lose it and be mirrored about another object.
fn an_outline_waits(doc: &Document, keep: &BTreeSet<ObjectId>) -> bool {
    let overflow = doc.overflow_leaves();
    doc.objects
        .iter()
        .filter(|o| keep.contains(&o.id))
        .flat_map(|o| crate::offset::links::sources_of(doc, o))
        .any(|source| overflow.contains_key(&source.id))
}

/// A design to [`put`] on the list, not yet worked out.
#[derive(Clone)]
pub struct Taken {
    from: From,
    /// The name its entry gets instead of its own.
    called: Option<String>,
    count: u32,
}

impl Taken {
    fn of(from: From) -> Self {
        Self {
            from,
            called: None,
            count: 1,
        }
    }
}

#[derive(Clone)]
enum From {
    Open(Box<Open>),
    /// The design a job under Recent kept.
    Recent {
        config_dir: PathBuf,
        entry_id: String,
    },
}

/// An open design as it was at the click, not yet narrowed.
#[derive(Clone)]
struct Open {
    document: Document,
    only: Option<BTreeSet<ObjectId>>,
    /// The preset the machine would cut it with; `None` when it is not
    /// known here, and then the entry has no picture.
    plotter: Option<PlotterProfile>,
    seed: Option<Arc<CutGeometry>>,
    mat_light: [u8; 3],
    machine: Option<(crate::machines::MachineId, String)>,
    plotter_name: String,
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
    Ok(Taken::of(From::Open(Box::new(Open {
        plotter: s.plotter_on(planned, machine).ok(),
        seed: st.cached_cut_geometry(),
        mat_light: s.prefs.mat_color_light,
        machine: machine.map(|m| (m.id.clone(), m.name.clone())),
        plotter_name: plotter_name(s, doc),
        selected: only.as_ref().and_then(|ids| name_of_one(doc, ids)),
        file: st
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|n| n.to_string_lossy().into_owned()),
        tab: crate::recovery::UNTITLED.into(),
        document: as_saved(s, st),
        only,
    }))))
}

/// The name of the preset `doc` is set to; empty when it is not here.
pub(crate) fn plotter_name(s: &Session, doc: &Document) -> String {
    let preset = s.profiles.plotter(&doc.job.plotter_id);
    preset.map_or_else(|_| String::new(), |p| p.name)
}

/// The document of `st` as an entry or a job's design keeps it: the name of
/// each material says later which one is gone, and the hands have their names
/// of now.
pub(crate) fn as_saved(s: &Session, st: &DocState) -> Document {
    let mut document = st.document.clone();
    s.names(st.id()).put_into(&mut document);
    for step in &mut document.job.steps {
        if step.material_name.is_empty()
            && let Ok(label) = crate::commands::profiles::material_label(s, &step.material_id)
        {
            crate::commands::profiles::put_label(step, &label);
        }
    }
    document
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
        if let From::Open(open) = &mut self.from {
            open.tab = name.into();
        }
        self
    }

    /// Its entry gets the name `name`, as [`crate::job::display_name`]
    /// gives it.
    pub fn named(self, name: String) -> Self {
        Self {
            called: Some(name),
            ..self
        }
    }

    /// Its entry asks for `count` copies, 1 to [`super::MAX_COUNT`].
    pub fn times(self, count: u32) -> Self {
        Self { count, ..self }
    }

    /// The name its entry gets; `None` for a design a job kept, which is
    /// not read yet.
    pub fn name(&self) -> Option<String> {
        if self.called.is_some() {
            return self.called.clone();
        }
        match &self.from {
            From::Open(open) => Some(open.name()),
            From::Recent { .. } => None,
        }
    }

    /// The entry, its design and its picture (empty when none can be
    /// drawn). Slow: call it without the session lock.
    pub fn finish(self) -> Result<(Entry, Document, Vec<u8>), CommandError> {
        let (mut entry, design, picture) = match self.from {
            From::Open(open) => open.finish(),
            From::Recent {
                config_dir,
                entry_id,
            } => kept_by_the_job(&config_dir, &entry_id),
        }?;
        entry.count = self.count;
        if let Some(name) = self.called {
            entry.name = name;
        }
        Ok((entry, design, picture))
    }
}

impl Open {
    fn name(&self) -> String {
        let name = [&self.selected, &self.file]
            .into_iter()
            .flatten()
            .find(|n| !n.trim().is_empty())
            .unwrap_or(&self.tab);
        crate::job::display_name(name)
    }

    fn finish(self) -> Result<(Entry, Document, Vec<u8>), CommandError> {
        let name = self.name();
        let knife = self
            .plotter
            .as_ref()
            .map(crate::commands::knife_of_plotter)
            .unwrap_or_default();
        let mut design = self.document;
        narrow(&mut design, self.only.as_ref(), knife, self.seed)?;
        let (size_mm, media_name) = measured(&design, knife, self.plotter.as_ref());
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
            .map_err(|e| eprintln!("warning: cannot draw the cut list picture: {e}"))
            .ok()
        });
        let (machine, machine_name) = self.machine.unzip();
        let entry = Entry {
            id: EntryId::generate(),
            name,
            date: crate::cutlog::now(),
            machine,
            machine_name: machine_name.unwrap_or_default(),
            plotter_name: self.plotter_name,
            media_name,
            job: design.job.clone(),
            size_mm,
            count: 1,
            left: None,
            out: Vec::new(),
        };
        Ok((entry, design, picture.unwrap_or_default()))
    }
}

/// The size of what the narrowed `design` cuts, and the name of its mat on
/// `plotter`; empty when that is not known.
fn measured(
    design: &Document,
    knife: Knife,
    plotter: Option<&PlotterProfile>,
) -> ((f64, f64), String) {
    let left = crate::offset::links::left_out(design);
    let cut: Vec<ObjectId> = design
        .objects
        .iter()
        .filter(|o| o.bridge.is_none() && crate::offset::links::is_cut(o, &left))
        .map(|o| o.id)
        .collect();
    let size = crate::commands::common_box(design, &cut, knife)
        .map_or((0.0, 0.0), |b| (b.width(), b.height()));
    let media = plotter.and_then(|p| p.media.iter().find(|m| m.id == design.job.media_id));
    (size, media.map_or_else(String::new, |m| m.name.clone()))
}

/// The head and design that `job`, logged as `logged`, keeps for the list;
/// `None` for a job without a design and for one that cuts a test pattern.
/// Refused like [`narrow`]. Slow.
pub(crate) fn of_job(
    job: &FrozenJob,
    frozen: &Document,
    only: Option<&BTreeSet<ObjectId>>,
    plotter_name: &str,
    logged: &CutEntry,
) -> Result<Option<(Entry, Document)>, CommandError> {
    if cuts_a_test(frozen, &chosen(frozen, only).1) {
        return Ok(None);
    }
    let knife = crate::commands::knife_of_plotter(&job.profile);
    let mut design = Document::clone(frozen);
    narrow(&mut design, only, knife, None)?;
    let (size_mm, media_name) = measured(&design, knife, Some(&job.profile));
    let entry = Entry {
        id: EntryId(logged.id.clone()),
        name: crate::job::display_name(&logged.document),
        date: logged.date.clone(),
        machine: Some(job.machine.clone()),
        machine_name: job.machine_name.clone(),
        plotter_name: plotter_name.into(),
        media_name,
        job: design.job.clone(),
        size_mm,
        count: 1,
        left: None,
        out: Vec::new(),
    };
    Ok(Some((entry, design)))
}

/// What the job `entry_id` kept, as a new entry of one copy.
fn kept_by_the_job(
    config_dir: &Path,
    entry_id: &str,
) -> Result<(Entry, Document, Vec<u8>), CommandError> {
    let (head, design) = stored::design_with_head(config_dir, entry_id)
        .map_err(|why| CommandError::Refused(why.text().into()))?;
    let picture = stored::design_path(config_dir, entry_id)
        .and_then(|path| super::store::read_picture_at(&path))
        .unwrap_or_default();
    let entry = Entry {
        id: EntryId::generate(),
        date: crate::cutlog::now(),
        ..head
    };
    Ok((entry, design, picture))
}

/// Narrows `doc`, or `only` these objects of it, so that it is cut as a
/// one-off send cuts them ([`crate::job::restrict`]). Of what is not cut,
/// only what may have a say in that stays, uncut ([`kept`]). The other
/// objects, and the bridges and steps without anything to do, go, and every
/// Auto-arrange and Auto-copy group becomes a normal one. Description, notes
/// and hidden hints go. Refused with [`OUTLINE_WAITS`].
///
/// One difference is meant: the entry is a design of its own, so mirroring,
/// "as laid out" and "each group in place", looks at the chosen objects
/// only.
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
            all = doc.objects.iter().map(|o| o.id).collect();
            &all
        }
    };
    // A whole job leaves out a test cut on its own before, which restrict
    // would cut again.
    let alone: BTreeSet<ObjectId> = match only {
        Some(_) => BTreeSet::new(),
        None => doc
            .objects
            .iter()
            .filter(|o| o.cut_alone)
            .map(|o| o.id)
            .collect(),
    };
    crate::job::restrict(doc, ids, knife, seed.clone())?;
    for o in doc.objects.iter_mut().filter(|o| alone.contains(&o.id)) {
        o.cut_enabled = false;
    }

    let among: BTreeSet<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
    let cut = would_be_cut(doc, &among, false);
    if cut.is_empty() {
        return Err(CommandError::Refused(
            crate::job::NOTHING_SELECTED_IS_CUT.into(),
        ));
    }
    let keep = kept(doc, &among, &cut);
    if an_outline_waits(doc, &keep) {
        return Err(CommandError::Refused(OUTLINE_WAITS.into()));
    }
    doc.objects
        .retain(|o| o.bridge.is_some() || keep.contains(&o.id));
    plain_without_their_original(doc);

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
    // What stays without being cut stays so: a plain group, or an outline
    // that went, no longer keeps it out of the cut.
    let left = crate::offset::links::left_out(doc);
    for o in &mut doc.objects {
        if o.bridge.is_none() && !cut.contains(&o.id) && crate::offset::links::is_cut(o, &left) {
            o.cut_enabled = false;
        }
    }

    let left = crate::offset::links::left_out(doc);
    let steps: Vec<_> = doc
        .job
        .steps
        .iter()
        .filter(|step| crate::jobs::freeze::holds_a_cut(doc, &left, step))
        .cloned()
        .collect();
    doc.job.steps = steps;
    out_of_sight_in_their_outline_step(doc);
    drop_idle_bridges(doc, knife, seed);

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

/// Makes plain every copy in another step that lost its original.
fn plain_without_their_original(doc: &mut Document) {
    let there: BTreeSet<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
    let lost: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.projection.is_some_and(|p| !there.contains(&p.source)))
        .map(|o| o.id)
        .collect();
    for id in lost {
        crate::projection::make_plain(doc, id);
    }
}

/// A source of an outline can lie in a step where nothing is cut, which is
/// gone. It moves to the step of its outline, hidden: there it is not cut,
/// covers nothing, and the outline still follows it.
fn out_of_sight_in_their_outline_step(doc: &mut Document) {
    let moves: Vec<(ObjectId, StepId)> = doc
        .objects
        .iter()
        .filter(|o| o.bridge.is_none() && doc.job.step(o.step).is_none())
        .filter_map(|o| {
            let outline = *crate::offset::links::outlines_of(doc, o.id).first()?;
            Some((o.id, doc.get(outline)?.step))
        })
        .collect();
    for (id, step) in moves {
        if let Some(o) = doc.get_mut(id) {
            o.step = step;
            o.visible = false;
        }
    }
}

/// Takes out the bridges that hold nothing any more. A bridge holds objects
/// of its own step only.
fn drop_idle_bridges(doc: &mut Document, knife: Knife, seed: Option<Arc<CutGeometry>>) {
    if doc.objects.iter().all(|o| o.bridge.is_none()) {
        return;
    }
    let cut = crate::commands::bridge::bridged_cut(doc, knife, seed);
    let idle: BTreeSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.bridge.is_some())
        .filter(|o| {
            let hosts = cut
                .bridges
                .as_ref()
                .map_or_else(Vec::new, |l| l.hosts_of(o.id));
            doc.job.step(o.step).is_none()
                || crate::commands::bridge::own_step(doc, o.id, hosts).is_empty()
        })
        .map(|o| o.id)
        .collect();
    doc.objects.retain(|o| !idle.contains(&o.id));
}

/// The design of the job `entry_id` under Recent, to [`put`] on the list.
/// Reads nothing yet.
pub fn recent(config_dir: &Path, entry_id: &str) -> Taken {
    Taken::of(From::Recent {
        config_dir: config_dir.to_path_buf(),
        entry_id: entry_id.into(),
    })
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
    let _between_processes = crate::locks::CutListLock::wait(&config_dir);
    let entry = super::written(&config_dir, entry, &design, &picture)
        .map_err(|e| CommandError::Failed(format!("{NOT_WRITTEN}{e}")))?;
    lock(session).cut_list.hold(entry.clone());
    Ok(entry)
}
