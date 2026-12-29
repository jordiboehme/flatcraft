//! A new job goes around what is already cut on its sheets.
//!
//! The files with the outlines are read without the session lock and handed
//! in ([`Reading`], [`hand_in`], both in one: [`catch_up`]). A command only
//! takes what was handed in for the ticks as they are now ([`Around::of`]).
//! What was not read yet is never taken for free: a command that looks for a
//! place refuses ([`UNREAD`]), and any other one says it in its answer.
//!
//! The undo steps hold whole designs, so undo and redo bring back what a
//! command did then, whatever is ticked or left of the files now.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::document::{Document, Mirror, ObjectId, StepId, Tool, WeedLines};
use flatcraft_core::nodes::Tree;
use kurbo::{Rect, Vec2};
use serde_json::{Value, json};

use super::{Ghosts, Look, OnMat, SheetKey, sheet};
use crate::cut_list::sheet::Pick;
use crate::cutgeom::Knife;
use crate::mirror::{CutFlip, MirrorFacts, cut_flip};
use crate::offset::links::{is_cut, left_out};
use crate::placement::{EarlierCuts, FRAME_FIT_MM, keep_off, nearer};
use crate::session::{CommandError, CutLogKey, DocState, Origin, Session};
use crate::start::drawn_bounds;

/// Why nothing is placed while the files are not read.
pub const UNREAD: &str = "The outlines of the earlier cuts are not read yet, so nothing was moved. Try again in a moment.";

/// Why a whole mirrored design finds no room so easily.
pub const AS_ONE: &str = "Whole layout mirrors the design as one, so it only goes where all of it is clear of the earlier cuts.";

/// The command that [`place`] runs.
pub const PLACE: &str = "arrange.next_to_earlier_cuts";

/// How much nearer than the distance still counts as the distance, mm: the
/// packer lets a box reach [`FRAME_FIT_MM`] into the room next to it, on
/// both sides.
const NEAR_SLACK_MM: f64 = 2.0 * FRAME_FIT_MM + crate::placement::GAP_EPS;

/// How many sheets are remembered as read.
const MOST_SHEETS: usize = 16;

// --------------------------------------------------------------------- reading

/// Where the ticked jobs of one sheet cut, as the files said it.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub key: SheetKey,
    pub ghosts: Ghosts,
    /// The ticks and the cut log it was read for.
    jobs: Vec<String>,
    colour: Option<[u8; 3]>,
    log: CutLogKey,
}

/// What has to be read before a design is placed. Taken under the session
/// lock, read without it.
#[derive(Debug, Default)]
pub struct Reading(Vec<(Look, CutLogKey)>);

impl Reading {
    /// Of the active design: the sheets of all its steps that are not read as
    /// they are ticked now. With `again` also those that lacked a job, whose
    /// outline may have been written since. Nothing while it is off or
    /// nothing is ticked: no file is touched then.
    pub fn of(s: &Session, again: bool) -> Self {
        Self::of_design(s, s.doc(), again)
    }

    fn of_design(s: &Session, st: &DocState, again: bool) -> Self {
        let doc = &st.document;
        let Some(at) = switched_on(s, st) else {
            return Self::default();
        };
        let mut looks = Self::default();
        for key in needed(doc).map(|step| at.key(doc, step)) {
            looks.add(s, key, |s, key, jobs| {
                let known = current(s, key, jobs);
                known.is_none_or(|k| again && !k.ghosts.missing.is_empty())
            });
        }
        looks
    }

    fn add(
        &mut self,
        s: &Session,
        key: SheetKey,
        wanted: impl Fn(&Session, &SheetKey, &super::Sheet) -> bool,
    ) {
        let ticks = sheet(s, &key);
        let there = self.0.iter().any(|(look, _)| look.key == key);
        if there || ticks.jobs.is_empty() || !wanted(s, &key, &ticks) {
            return;
        }
        let (at, log) = s.cut_log_keyed();
        let look = Look {
            key,
            sheet: ticks,
            config_dir: s.config_dir.clone(),
            log,
        };
        self.0.push((look, at));
    }

    /// Nothing is to be read.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Reads the files. Slow: never on the UI thread or under the session
    /// lock.
    pub fn read(self) -> Vec<Known> {
        let one = |(look, log): (Look, CutLogKey)| Known {
            ghosts: look.ghosts(),
            jobs: look.sheet.jobs,
            colour: look.sheet.colour,
            key: look.key,
            log,
        };
        self.0.into_iter().map(one).collect()
    }
}

/// Puts what was read into the session. Quick.
pub fn hand_in(s: &mut Session, read: Vec<Known>) {
    for new in read {
        s.earlier_known.retain(|k| k.key != new.key);
        s.earlier_known.push(Arc::new(new));
    }
    let too_many = s.earlier_known.len().saturating_sub(MOST_SHEETS);
    s.earlier_known.drain(..too_many);
}

/// What was read of the sheet `key`, when it is as it is ticked now: what the
/// window draws, so it reads the files once for both.
pub fn known(s: &Session, key: &SheetKey) -> Option<Arc<Known>> {
    current(s, key, &sheet(s, key))
}

fn current(s: &Session, key: &SheetKey, ticks: &super::Sheet) -> Option<Arc<Known>> {
    let of_key = s.earlier_known.iter().find(|k| k.key == *key)?;
    let same = of_key.jobs == ticks.jobs
        && of_key.colour == ticks.colour
        && of_key.log == s.cut_log_keyed().0;
    same.then(|| Arc::clone(of_key))
}

/// Reads what the active design needs and hands it in, holding the session
/// lock only for moments. Slow: call it without the lock. `again` as in
/// [`Reading::of`].
pub fn catch_up(session: &Mutex<Session>, again: bool) {
    catch_up_in(session, None, again);
}

/// [`catch_up`] for the open design `doc`, else the active one.
pub(crate) fn catch_up_in(session: &Mutex<Session>, doc: Option<u64>, again: bool) {
    let lock = || session.lock().unwrap_or_else(PoisonError::into_inner);
    let mut again = again;
    // A job may end or a tick change while the files are read.
    for _ in 0..3 {
        let reading = {
            let mut s = lock();
            s.follow_machines();
            let index = doc.map_or(Ok(s.active), |id| s.doc_index(id));
            let Ok(index) = index else {
                return;
            };
            Reading::of_design(&s, &s.docs[index], again)
        };
        if reading.is_empty() {
            return;
        }
        let read = reading.read();
        hand_in(&mut lock(), read);
        again = false;
    }
}

/// The mat of the design `st` when it is on for its machine; `None` on a
/// roll, a file and a simulator too.
fn switched_on(s: &Session, st: &DocState) -> Option<OnMat> {
    // Cheap first: it is off for nearly everybody.
    if !(s.machines.list.iter()).any(|m| m.remembered.earlier.on) {
        return None;
    }
    let to = s.destination(st.id()).ok()?;
    if !to.machine.as_ref()?.remembered.earlier.on {
        return None;
    }
    OnMat::of(to, &st.document.job).ok()
}

/// The steps of `doc` that hold something, and the active one, which gets
/// what is new.
fn needed(doc: &Document) -> impl Iterator<Item = &flatcraft_core::document::Step> {
    let used: BTreeSet<StepId> = doc.objects.iter().map(|o| o.step).collect();
    let active = doc.active_step();
    (doc.job.steps.iter()).filter(move |s| s.id == active || used.contains(&s.id))
}

// ------------------------------------------------------------- around the cuts

/// What earlier cuts take on the sheets of a design.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Around {
    /// The least distance to them, mm.
    pub distance_mm: f64,
    /// What to tell the person of each ticked job whose place is not known.
    pub missing: Vec<String>,
    /// Something ticked was not read yet.
    pub unread: bool,
    sheets: Vec<Arc<Known>>,
    /// Which of `sheets` a step is cut from; none for a sheet where nothing
    /// is ticked.
    of: BTreeMap<StepId, usize>,
}

/// The objects of a design that are too near to an earlier cut, and what else
/// there is to say.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub distance_mm: f64,
    /// As they are cut, a mirrored one on its other side.
    pub too_near: Vec<ObjectId>,
    /// The names of the steps whose weeding lines may run over an earlier
    /// cut.
    pub weeding: Vec<String>,
    /// As [`Around::missing`].
    pub missing: Vec<String>,
    /// As [`Around::unread`].
    pub unread: bool,
}

impl Around {
    /// Around what was handed in for the design `st`. It reads no outline.
    pub fn of(s: &Session, st: &DocState) -> Self {
        let Some(at) = switched_on(s, st) else {
            return Self::default();
        };
        let mut around = Self::default();
        let doc = &st.document;
        for step in needed(doc) {
            let key = at.key(doc, step);
            let ticks = sheet(s, &key);
            around.distance_mm = ticks.distance_mm;
            if ticks.jobs.is_empty() {
                continue;
            }
            let Some(known) = current(s, &key, &ticks) else {
                around.unread = true;
                continue;
            };
            let there = around.sheets.iter().position(|k| k.key == key);
            let i = there.unwrap_or_else(|| {
                for why in &known.ghosts.missing {
                    if !around.missing.contains(why) {
                        around.missing.push(why.clone());
                    }
                }
                around.sheets.push(known);
                around.sheets.len() - 1
            });
            around.of.insert(step.id, i);
        }
        around
    }

    /// Nothing is ticked, or it is off.
    pub(crate) fn is_idle(&self) -> bool {
        self.sheets.is_empty() && !self.unread
    }

    /// Refuses while something ticked was not read.
    pub(crate) fn ready(self) -> Result<Self, CommandError> {
        match self.unread {
            true => Err(CommandError::Refused(UNREAD.into())),
            false => Ok(self),
        }
    }

    /// The boxes on the sheets of `steps`.
    fn boxes(&self, steps: &BTreeSet<StepId>) -> Vec<Rect> {
        let sheets: BTreeSet<usize> = steps
            .iter()
            .filter_map(|s| self.of.get(s).copied())
            .collect();
        let boxes = sheets.iter().flat_map(|i| &self.sheets[*i].ghosts.boxes);
        boxes.copied().collect()
    }

    /// The boxes on the sheet of `step` as obstacles for a search that keeps
    /// `spacing`.
    pub(crate) fn of_step(&self, step: StepId, spacing: f64) -> Vec<Rect> {
        self.obstacles(&BTreeSet::from([step]), spacing)
    }

    fn obstacles(&self, steps: &BTreeSet<StepId>, spacing: f64) -> Vec<Rect> {
        keep_off(&self.boxes(steps), self.distance_mm, spacing)
    }

    /// The boxes that the objects `ids` must not come near, with those of
    /// every step they are also cut in.
    pub(crate) fn boxes_for(&self, doc: &Document, ids: &[ObjectId]) -> Vec<Rect> {
        if self.sheets.is_empty() {
            return Vec::new();
        }
        self.boxes(&Kin::of(doc).steps(ids))
    }

    /// [`Around::boxes_for`] as obstacles for a search that keeps `spacing`.
    pub(crate) fn obstacles_for(
        &self,
        doc: &Document,
        ids: &[ObjectId],
        spacing: f64,
    ) -> Vec<Rect> {
        keep_off(&self.boxes_for(doc, ids), self.distance_mm, spacing)
    }

    /// The obstacles of the Auto-arrange group `g`, whether it arranges
    /// around other objects or not.
    pub(crate) fn of_group(&self, doc: &Document, tree: &Tree, g: ObjectId) -> Vec<Rect> {
        let Some(a) = doc.group_node(g).and_then(|n| n.auto_arrange.as_ref()) else {
            return Vec::new();
        };
        if self.sheets.is_empty() {
            return Vec::new();
        }
        self.obstacles_for(doc, &tree.leaves_of(g), a.spacing_mm)
    }

    /// For Arrange once: `units` are the objects with what each packs as.
    pub(crate) fn for_units(
        &self,
        doc: &Document,
        units: &[(ObjectId, ObjectId)],
        as_one: bool,
    ) -> EarlierCuts<ObjectId> {
        let mut cuts = EarlierCuts {
            distance: self.distance_mm,
            as_one,
            ..Default::default()
        };
        if self.sheets.is_empty() {
            return cuts;
        }
        let kin = Kin::of(doc);
        let mut steps: BTreeMap<ObjectId, BTreeSet<StepId>> = BTreeMap::new();
        for (unit, object) in units {
            let own = steps.entry(*unit).or_default();
            own.extend(kin.steps(std::slice::from_ref(object)));
        }
        let mut lists: BTreeMap<BTreeSet<usize>, usize> = BTreeMap::new();
        for (unit, steps) in steps {
            let sheets = steps.iter().filter_map(|s| self.of.get(s).copied());
            let next = lists.len();
            let list = *lists.entry(sheets.collect()).or_insert(next);
            if list == next {
                cuts.sheets.push(self.boxes(&steps));
            }
            cuts.of.insert(unit, list);
        }
        cuts
    }

    /// What of the design is too near to an earlier cut as it is cut, and
    /// whose weeding is.
    pub(crate) fn found(&self, doc: &Document, facts: &MirrorFacts, knife: Knife) -> Found {
        let mut found = Found {
            distance_mm: self.distance_mm,
            missing: self.missing.clone(),
            unread: self.unread,
            ..Default::default()
        };
        if self.sheets.is_empty() {
            return found;
        }
        let lies = as_cut(doc, cut_flip(doc, facts, knife).as_ref(), knife);
        for (id, step, b) in &lies {
            if self.is_near(*step, *b) {
                found.too_near.push(*id);
            }
        }
        for zone in weeding(doc, &lies) {
            let step = doc.job.step(zone.step);
            let Some(step) = step.filter(|_| self.is_crossed(&zone)) else {
                continue;
            };
            if !found.weeding.contains(&step.name) {
                found.weeding.push(step.name.clone());
            }
        }
        found
    }

    fn ghosts(&self, step: StepId) -> &[Rect] {
        let sheet = self.of.get(&step).map(|i| &self.sheets[*i]);
        sheet.map_or(&[], |known| known.ghosts.boxes.as_slice())
    }

    fn is_near(&self, step: StepId, b: Rect) -> bool {
        let distance = self.distance_mm - NEAR_SLACK_MM;
        self.ghosts(step).iter().any(|g| nearer(b, *g, distance))
    }

    /// Whether the weeding `zone` may run over an earlier cut. A box alone is
    /// only its four sides.
    fn is_crossed(&self, zone: &Weeding) -> bool {
        let distance = self.distance_mm - NEAR_SLACK_MM;
        let inside = zone.around.inflate(-self.distance_mm, -self.distance_mm);
        self.ghosts(zone.step).iter().any(|g| {
            let within =
                g.x0 > inside.x0 && g.y0 > inside.y0 && g.x1 < inside.x1 && g.y1 < inside.y1;
            nearer(zone.around, *g, distance) && (zone.lines || !within)
        })
    }

    /// How far the whole design moves as one block to be clear of the
    /// earlier cuts of all its sheets. Weeding lines go with it.
    fn shift(&self, doc: &Document, facts: &MirrorFacts, area: Rect, knife: Knife) -> Placed {
        let found = self.found(doc, facts, knife);
        if found.too_near.is_empty() && found.weeding.is_empty() {
            return Placed::Free;
        }
        let lies = as_cut(doc, cut_flip(doc, facts, knife).as_ref(), knife);
        let mut parts: BTreeMap<StepId, Rect> = BTreeMap::new();
        let mut add = |step: StepId, b: Rect| {
            let all = parts.entry(step).or_insert(b);
            *all = all.union(b);
        };
        for (_, step, b) in &lies {
            add(*step, *b);
        }
        for zone in weeding(doc, &lies) {
            add(zone.step, zone.around);
        }
        // Its objects would be arranged anew with an earlier cut in the frame.
        let tree = doc.tree();
        let kin = Kin::of(doc);
        for g in &doc.groups {
            let leaves = tree.leaves_of(g.id);
            let shown = |id: &ObjectId| doc.get(*id).is_some_and(|o| o.visible);
            if let Some(a) = g.auto_arrange.as_ref().filter(|_| leaves.iter().any(shown)) {
                for step in kin.steps(&leaves) {
                    add(step, a.frame);
                }
            }
        }
        let Some(block) = parts.values().copied().reduce(|a, b| a.union(b)) else {
            return Placed::Free;
        };
        // Each step lies somewhere in the block, and only its own sheet
        // counts for it: the boxes are moved the other way instead.
        let taken: Vec<Rect> = (parts.iter())
            .flat_map(|(step, own)| {
                let before = own.origin() - block.origin();
                let behind = Vec2::new(block.x1 - own.x1, block.y1 - own.y1);
                (self.ghosts(*step).iter()).map(move |g| {
                    let (from, to) = (g.origin() + behind, Vec2::new(g.x1, g.y1) - before);
                    Rect::new(from.x, from.y, to.x, to.y)
                })
            })
            .collect();
        let size = block.size().to_vec2();
        let spot = crate::placement::nearest_free_spot(
            area,
            &taken,
            size,
            self.distance_mm,
            block.origin(),
        );
        spot.map_or(Placed::NoRoom, |p| Placed::Moved(p - block.origin()))
    }
}

/// The steps an object is cut in: its own, and those of what moves with it,
/// which are its projections, its original and its outlines.
struct Kin {
    /// By what moves: the original of a projection, the sources of an
    /// outline.
    steps: BTreeMap<ObjectId, BTreeSet<StepId>>,
    /// What moves for each object that does not move itself.
    movers: BTreeMap<ObjectId, Vec<ObjectId>>,
}

impl Kin {
    fn of(doc: &Document) -> Self {
        let mut kin = Self {
            steps: BTreeMap::new(),
            movers: BTreeMap::new(),
        };
        for o in &doc.objects {
            if o.projection.is_none() && o.offset.is_none() {
                kin.steps.entry(o.id).or_default().insert(o.step);
                continue;
            }
            let movers = crate::offset::links::redirect(doc, &[o.id]);
            for id in &movers {
                kin.steps.entry(*id).or_default().insert(o.step);
            }
            kin.movers.insert(o.id, movers);
        }
        kin
    }

    fn steps(&self, ids: &[ObjectId]) -> BTreeSet<StepId> {
        let mut steps = BTreeSet::new();
        for id in ids {
            let movers = self.movers.get(id).map(Vec::as_slice);
            for mover in movers.unwrap_or(std::slice::from_ref(id)) {
                steps.extend(self.steps.get(mover).into_iter().flatten());
            }
        }
        steps
    }
}

/// The box of each object of `doc` that is cut, where `flip` cuts it.
fn as_cut(doc: &Document, flip: Option<&CutFlip>, knife: Knife) -> Vec<(ObjectId, StepId, Rect)> {
    let left = left_out(doc);
    let cut = (doc.objects.iter()).filter(|o| o.bridge.is_none() && is_cut(o, &left));
    let lies = cut.filter_map(|o| {
        let b = drawn_bounds(doc, o, knife)?;
        let b = match flip.and_then(|f| f.axes.get(&o.id)) {
            Some(x) => Rect::new(2.0 * x - b.x1, b.y0, 2.0 * x - b.x0, b.y1),
            None => b,
        };
        Some((o.id, o.step, b))
    });
    lies.collect()
}

/// Where a step cuts its weeding.
struct Weeding {
    step: StepId,
    around: Rect,
    /// Lines across it too.
    lines: bool,
}

/// The weeding of `doc`, whose objects are cut at `lies`: around each object
/// or around all of a step, as the step has it.
fn weeding(doc: &Document, lies: &[(ObjectId, StepId, Rect)]) -> Vec<Weeding> {
    let mut all = Vec::new();
    let steps = doc.job.steps.iter();
    for step in steps.filter(|s| s.tool == Tool::Blade && s.weed.any()) {
        let own = lies
            .iter()
            .filter(|(_, s, _)| *s == step.id)
            .map(|(.., b)| *b);
        let boxes: Vec<Rect> = match step.weed.per_object {
            true => own.collect(),
            false => own.reduce(|a, b| a.union(b)).into_iter().collect(),
        };
        let margin = step.weed.margin_mm;
        all.extend(boxes.into_iter().map(|b| Weeding {
            step: step.id,
            around: b.inflate(margin, margin),
            lines: step.weed.lines != WeedLines::Off,
        }));
    }
    all
}

/// Whether the job of `doc` is flipped as a whole when it is cut.
pub(crate) fn flips_as_one(s: &Session, doc: &Document) -> bool {
    let facts = MirrorFacts::from_session(doc, s);
    facts.choice == Some(Mirror::Layout) && !facts.mirrored().is_empty()
}

// --------------------------------------------------------------------- answers

/// What is to say of the design `st`: `None` while it is off or nothing is
/// ticked.
pub(crate) fn found(s: &Session, st: &DocState) -> Option<Found> {
    let around = Around::of(s, st);
    if around.is_idle() {
        return None;
    }
    let doc = &st.document;
    let knife = crate::commands::knife_for(&s.profiles, &doc.job.plotter_id);
    Some(around.found(doc, &MirrorFacts::from_session(doc, s), knife))
}

impl Found {
    /// What was not looked at, in sentences.
    pub fn not_known(&self) -> Vec<String> {
        let missing = self.missing.iter().map(|why| not_known(why));
        let unread = self.unread.then(|| {
            "The outlines of the earlier cuts are not read yet, so I cannot say whether the design lies on one."
                .to_string()
        });
        missing.chain(unread).collect()
    }

    /// The weeding lines that may run over an earlier cut, in a sentence.
    pub fn of_weeding(&self) -> Option<String> {
        let names: Vec<&str> = self.weeding.iter().map(String::as_str).collect();
        (!names.is_empty()).then(|| {
            format!(
                "The weeding lines of {} may run over an earlier cut.",
                crate::report::names(&names)
            )
        })
    }

    /// The `earlier_cuts` of a command's answer.
    fn answer(&self) -> Value {
        let mut warnings = self.not_known();
        if !self.too_near.is_empty() {
            warnings.push(format!(
                "The objects in too_near lie on an earlier cut or nearer to one than {} mm.",
                self.distance_mm
            ));
        }
        warnings.extend(self.of_weeding());
        let too_near: Vec<u64> = self.too_near.iter().map(|id| id.0).collect();
        json!({
            "distance_mm": self.distance_mm,
            "too_near": too_near,
            "missing": self.missing,
            "warnings": warnings,
        })
    }
}

/// The sentence for a ticked job whose place is not known; `why` is its name
/// with the reason ([`Ghosts::missing`]).
pub(crate) fn not_known(why: &str) -> String {
    format!(
        "I do not know where one of the ticked jobs was cut, so the design may lie on it. {why}"
    )
}

/// Whether the command `id` has to know the earlier cuts ([`catch_up`]): `None`
/// when it has not, else whether it asks again for a job without an outline.
/// A command that changes a design may arrange its Auto-arrange groups.
pub(crate) fn reads(id: &str) -> Option<bool> {
    let places = answers(id) || matches!(id, "document.check" | "tools.offset_series");
    let changes = || crate::registry::get(id).is_some_and(|c| c.mutates_document());
    (places || changes()).then_some(places)
}

/// Whether a caller without the session lock runs the command `id` with
/// [`crate::unlocked::execute`], which reads the earlier cuts first.
pub fn may_read(id: &str) -> bool {
    reads(id).is_some()
}

/// Whether the answer of the command `id` says how the design lies to the
/// earlier cuts: those that place objects.
fn answers(id: &str) -> bool {
    id.starts_with("arrange.")
        || id.starts_with("group.auto_")
        || id.starts_with("group.set_auto_")
        || id.starts_with("object.import")
        || id.starts_with("object.paste")
        || matches!(
            id,
            "object.place_beside"
                | "object.duplicate"
                | "tools.test_patterns"
                | "materials.force_ladder"
        )
}

/// Adds `earlier_cuts` to the answer of the command `id` in the design at
/// `index`, once everything lies where it stays. Nothing while it is off or
/// nothing is ticked.
pub(crate) fn add_to_answer(s: &Session, index: usize, id: &str, reply: &mut Value) {
    let st = &s.docs[index];
    if !answers(id) && !crate::auto_group::pass::has_auto(&st.document) {
        return;
    }
    if let (Some(reply), Some(found)) = (reply.as_object_mut(), found(s, st)) {
        reply.insert("earlier_cuts".into(), found.answer());
    }
}

// ----------------------------------------------------------------- as one block

/// What [`place`] did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placed {
    /// It was clear of every earlier cut already: no undo step.
    Free,
    Moved(Vec2),
    /// There is no spot for it as it is; nothing moved.
    NoRoom,
}

/// [`Placed`] and what is to say about it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedNext {
    pub placed: Placed,
    /// As [`Around::missing`]: `placed` says nothing about these jobs.
    pub missing: Vec<String>,
}

/// Moves the whole active design as one block to the nearest free spot next
/// to the ticked jobs when it lies on one of them or too near, in one undo
/// step. It is never turned. Slow, since it reads the files: call it without
/// the session lock.
pub fn place(session: &Mutex<Session>) -> Result<PlacedNext, CommandError> {
    let reply = crate::unlocked::execute(session, PLACE, json!({}), Origin::User)?;
    let moved: Option<[f64; 2]> = serde_json::from_value(reply["moved_by_mm"].clone()).ok();
    let placed = match (reply["placed"].as_str(), moved) {
        (Some("moved"), Some([x, y])) => Placed::Moved(Vec2::new(x, y)),
        (Some("no_room"), _) => Placed::NoRoom,
        _ => Placed::Free,
    };
    let missing = serde_json::from_value(reply["earlier_cuts"]["missing"].clone());
    Ok(PlacedNext {
        placed,
        missing: missing.unwrap_or_default(),
    })
}

/// [`place`] under the lock, for its command.
pub(crate) fn place_block(s: &Session) -> Result<Placed, CommandError> {
    let around = Around::of(s, s.doc()).ready()?;
    if around.is_idle() {
        return Ok(Placed::Free);
    }
    let area = crate::commands::cutting_area(s)?;
    let doc = &s.doc().document;
    let facts = MirrorFacts::from_session(doc, s);
    Ok(around.shift(doc, &facts, area, crate::commands::knife_of(s)))
}

// ------------------------------------------------------------------ the cut list

/// What earlier cuts take on the sheet of designs that are cut together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OnSheet {
    /// The boxes of all sheets the designs are cut from: a piece is a whole
    /// design with all its steps.
    pub boxes: Vec<Rect>,
    /// The least distance to them, mm.
    pub distance_mm: f64,
    /// As [`Around::missing`].
    pub missing: Vec<String>,
    /// The ticks it was read for.
    pub ticks: Vec<(SheetKey, Vec<String>)>,
}

impl OnSheet {
    /// What takes nothing.
    pub const NOTHING: Self = Self {
        boxes: Vec::new(),
        distance_mm: 0.0,
        missing: Vec::new(),
        ticks: Vec::new(),
    };

    /// Whether the same jobs are ticked in `s`: one may have ended since.
    pub fn is_current(&self, s: &Session) -> bool {
        let same = |(key, jobs): &(SheetKey, Vec<String>)| sheet(s, key).jobs == *jobs;
        self.ticks.iter().all(same)
    }

    /// Reads it for `picks`; nothing while it is off for their machine, on a
    /// roll and without a tick. Slow: call it without the session lock.
    pub fn read(s: &Session, picks: &[Pick]) -> Self {
        let mut reading = Reading::default();
        let mut own = Self::NOTHING;
        for pick in picks.iter().filter(|p| p.count > 0) {
            let job = &pick.entry.job;
            let to = s.destination_of(pick.entry.machine.as_ref(), &job.plotter_id);
            let on = |to: &crate::destination::Destination| {
                to.machine.as_ref().is_some_and(|m| m.remembered.earlier.on)
            };
            let at = to.ok().filter(on).and_then(|to| OnMat::of(to, job).ok());
            let Some(at) = at else {
                continue;
            };
            let mut doc = (*pick.design).clone();
            doc.job = job.clone();
            let left = left_out(&doc);
            let cut = |o: &&flatcraft_core::document::Object| is_cut(o, &left);
            let used: BTreeSet<StepId> = doc.objects.iter().filter(cut).map(|o| o.step).collect();
            for step in doc.job.steps.iter().filter(|s| used.contains(&s.id)) {
                let key = at.key(&doc, step);
                let ticks = sheet(s, &key);
                own.distance_mm = ticks.distance_mm;
                own.ticks.push((key.clone(), ticks.jobs));
                reading.add(s, key, |_, _, _| true);
            }
        }
        for known in reading.read() {
            own.boxes.extend(known.ghosts.boxes);
            for why in known.ghosts.missing {
                if !own.missing.contains(&why) {
                    own.missing.push(why);
                }
            }
        }
        own
    }
}
