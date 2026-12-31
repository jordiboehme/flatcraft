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
use kurbo::{ParamCurveNearest as _, Point, Rect, Vec2};
use serde_json::{Value, json};

use super::ahead::JobSheets;
use super::start::Folders;
use super::{Ghosts, Look, OnMat, SheetKey, sheet};
use crate::by_shape::Outlines;
use crate::cut_list::sheet::Pick;
use crate::cutgeom::{Knife, Traced};
use crate::destination::Destination;
use crate::mirror::{CutFlip, MirrorFacts, cut_flip};
use crate::offset::links::{is_cut, left_out};
use crate::placement::{Beside, EarlierCuts, FRAME_FIT_MM, keep_off, nearer};
use crate::session::{CommandError, CutLogKey, DocState, Origin, Session};
use crate::start::{clipped, drawn, drawn_bounds, is_drawn};
use flatcraft_path::align::{ALIGN_CLEAR_MM, OtherStep};
use flatcraft_path::weed::merge_groups;

mod named;

pub(crate) use named::{Asked, Named};

/// Why nothing is placed while the files are not read.
pub const UNREAD: &str = "The outlines of the earlier cuts are not read yet, so nothing was moved. Try again in a moment.";

/// Why a whole mirrored design finds no room so easily.
pub const AS_ONE: &str = "Whole layout mirrors the design as one, so all of it has to be clear of the earlier cuts together. I found no such spot.";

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
            sheet: ticks,
            log,
            ..Look::at(s, key)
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
        let one = |(look, log)| Known::read(look, log);
        self.0.into_iter().map(one).collect()
    }
}

impl Known {
    /// Reads the files of `look`, whose cut log was read at `log`. Slow.
    pub(super) fn read(look: Look, log: CutLogKey) -> Self {
        Self {
            ghosts: look.ghosts(),
            jobs: look.sheet.jobs,
            colour: look.sheet.colour,
            key: look.key,
            log,
        }
    }

    /// One that nothing was cut on.
    #[cfg(test)]
    pub(crate) fn nothing() -> Self {
        let key = SheetKey {
            machine: crate::machines::MachineId("m".into()),
            mat_id: String::new(),
            material_id: String::new(),
            colour: None,
        };
        Self {
            key,
            ghosts: Ghosts::default(),
            jobs: Vec::new(),
            colour: None,
            log: Default::default(),
        }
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

pub(super) fn current(s: &Session, key: &SheetKey, ticks: &super::Sheet) -> Option<Arc<Known>> {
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
    let of = |s: &Session| doc.map_or(Ok(s.active), |id| s.doc_index(id));
    // What another FlatCraft cut that crashed meanwhile, before the ticks are
    // read.
    let on = {
        let s = lock();
        let index = of(&s)
            .ok()
            .filter(|i| switched_on(&s, &s.docs[*i]).is_some());
        index.map(|_| Folders::of(&s))
    };
    if let Some(at) = on {
        take_in_left(session, &at);
    }
    let mut again = again;
    // A job may end or a tick change while the files are read.
    for _ in 0..3 {
        let reading = {
            let mut s = lock();
            s.follow_machines();
            let Ok(index) = of(&s) else {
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

/// The folders to look in, when what another FlatCraft left that crashed
/// counts for the active design ([`take_in_left`]). Cheap.
pub fn left_behind(s: &Session) -> Option<Folders> {
    switched_on(s, s.doc())?;
    (!crate::begun::noted(&s.config_dir).is_empty()).then(|| Folders::of(s))
}

/// Makes earlier cuts of what a FlatCraft left that crashed in the middle of
/// a cut; whether there was any. What the person has to know of it is kept for
/// [`Session::take_prefs_warning`]. Slow: never on the UI thread or under the
/// session lock. The machines follow by [`Session::follow_tools`].
pub fn take_in_left(session: &Mutex<Session>, at: &Folders) -> bool {
    let more = crate::begun::take_in_more(at);
    let told = more.told.is_some();
    if told {
        let s = session.lock().unwrap_or_else(PoisonError::into_inner);
        s.jobs.tell_begun(more.told);
    }
    more.any || told
}

/// The mat of the design `st` when it is on for its machine; `None` on a
/// roll, a file and a simulator too.
fn switched_on(s: &Session, st: &DocState) -> Option<OnMat> {
    // Cheap first: it is off for nearly everybody.
    if !(s.machines.list.iter()).any(|m| m.remembered.earlier.on) {
        return None;
    }
    on_mat(s.destination(st.id()).ok()?, &st.document)
}

/// The mat of `doc` at `to` when it is on for that machine.
fn on_mat(to: Destination, doc: &Document) -> Option<OnMat> {
    let on = to.machine.as_ref()?.remembered.earlier.on;
    OnMat::of(to, &doc.job).ok().filter(|_| on)
}

/// The steps of `doc` that hold something, and the active one, which gets
/// what is new.
pub(super) fn needed(doc: &Document) -> impl Iterator<Item = &flatcraft_core::document::Step> {
    let used: BTreeSet<StepId> = doc.objects.iter().map(|o| o.step).collect();
    let active = doc.active_step();
    (doc.job.steps.iter()).filter(move |s| s.id == active || used.contains(&s.id))
}

/// The sheets of the steps of `st` on which earlier jobs are ticked.
pub(crate) fn sheets_with_cuts(s: &Session, st: &DocState) -> BTreeMap<StepId, SheetKey> {
    let doc = &st.document;
    let Some(at) = switched_on(s, st) else {
        return BTreeMap::new();
    };
    let sheets = needed(doc).map(|step| (step.id, at.key(doc, step)));
    let ticked = |(_, key): &(StepId, SheetKey)| !sheet(s, key).jobs.is_empty();
    sheets.filter(ticked).collect()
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
    /// Something that was ticked does not count any more
    /// ([`super::Sheet::moved`]): nothing goes around it.
    pub moved: bool,
    /// How far a bridge may cut beside the objects it holds, mm. What looks
    /// for a place by the boxes of objects keeps that much more.
    beside_mm: f64,
    sheets: Vec<Arc<Known>>,
    /// Which of `sheets` a step is cut from; none for a sheet where nothing
    /// is ticked.
    of: BTreeMap<StepId, usize>,
}

/// Which earlier cuts [`Around::of`] would go around, to see whether they
/// changed: cheap to make and to compare.
#[derive(Debug, Clone, Default)]
pub struct Seen(Vec<(SheetKey, super::Sheet, Option<Arc<Known>>)>);

impl Seen {
    pub fn of(s: &Session, st: &DocState) -> Self {
        let sheets = sheets_with_cuts(s, st).into_values();
        Self(
            sheets
                .map(|key| {
                    let ticks = sheet(s, &key);
                    let known = current(s, &key, &ticks);
                    (key, ticks, known)
                })
                .collect(),
        )
    }
}

impl PartialEq for Seen {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: &Option<Arc<Known>>, b: &Option<Arc<Known>>| match (a, b) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        self.0.len() == other.0.len()
            && (self.0.iter().zip(&other.0))
                .all(|(a, b)| a.0 == b.0 && a.1 == b.1 && same(&a.2, &b.2))
    }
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
    /// The warm-up cut is too near to an earlier cut. Only a job that is
    /// planned knows where it goes ([`super::ahead`]).
    pub warm_up: bool,
    /// As [`Around::missing`].
    pub missing: Vec<String>,
    /// As [`Around::unread`].
    pub unread: bool,
    /// As [`Around::moved`].
    pub moved: bool,
}

impl Around {
    /// Around what was handed in for the design `st`. It reads no outline.
    pub fn of(s: &Session, st: &DocState) -> Self {
        let Some(at) = switched_on(s, st) else {
            return Self::default();
        };
        let mut around = Self::on(s, &st.document, &at, |key, ticks| current(s, key, ticks));
        if !around.sheets.is_empty() {
            let knife = crate::commands::knife_for(&s.profiles, &st.document.job.plotter_id);
            around.beside_mm = bridges_beside(&st.document, knife);
        }
        around
    }

    /// Around what `known` has for each sheet of `doc` on `at`.
    fn on(
        s: &Session,
        doc: &Document,
        at: &OnMat,
        known: impl Fn(&SheetKey, &super::Sheet) -> Option<Arc<Known>>,
    ) -> Self {
        let sheets = needed(doc).map(|step| (step.id, at.key(doc, step)));
        Self::over(sheets, |key| sheet(s, key), known)
    }

    /// Around what `known` has for each of `sheets`, with what is ticked
    /// there.
    pub(super) fn over(
        sheets: impl IntoIterator<Item = (StepId, SheetKey)>,
        ticks: impl Fn(&SheetKey) -> super::Sheet,
        known: impl Fn(&SheetKey, &super::Sheet) -> Option<Arc<Known>>,
    ) -> Self {
        let mut around = Self::default();
        for (step, key) in sheets {
            if let Some(i) = around.sheets.iter().position(|k| k.key == key) {
                around.of.insert(step, i);
                continue;
            }
            let ticks = ticks(&key);
            around.distance_mm = ticks.distance_mm;
            around.moved |= ticks.moved;
            if ticks.jobs.is_empty() {
                continue;
            }
            let Some(known) = known(&key, &ticks) else {
                around.unread = true;
                continue;
            };
            for why in &known.ghosts.missing {
                if !around.missing.contains(why) {
                    around.missing.push(why.clone());
                }
            }
            around.of.insert(step, around.sheets.len());
            around.sheets.push(known);
        }
        around
    }

    /// Nothing is ticked, or it is off.
    pub(crate) fn is_idle(&self) -> bool {
        self.sheets.is_empty() && !self.unread
    }

    /// Idle, and nothing that was ticked is left out.
    pub(super) fn says_nothing(&self) -> bool {
        self.is_idle() && !self.moved
    }

    /// Refuses while something ticked was not read.
    pub(crate) fn ready(self) -> Result<Self, CommandError> {
        match self.unread {
            true => Err(CommandError::Refused(UNREAD.into())),
            false => Ok(self),
        }
    }

    /// Which of the sheets the `steps` are cut from.
    fn sheets_of(&self, steps: &BTreeSet<StepId>) -> BTreeSet<usize> {
        let sheets = steps.iter().filter_map(|s| self.of.get(s).copied());
        sheets.collect()
    }

    /// The boxes on the sheets of `steps`.
    fn boxes(&self, steps: &BTreeSet<StepId>) -> Vec<Rect> {
        let sheets = self.sheets_of(steps);
        let boxes = sheets.iter().flat_map(|i| &self.sheets[*i].ghosts.boxes);
        boxes.copied().collect()
    }

    /// The lines on the sheets of `steps`, piece by piece.
    fn pieces(&self, steps: &BTreeSet<StepId>) -> Vec<Arc<Traced>> {
        let sheets = self.sheets_of(steps);
        let pieces = sheets.iter().flat_map(|i| &self.sheets[*i].ghosts.pieces);
        pieces.cloned().collect()
    }

    /// The lines that the objects `ids` must keep clear of, as
    /// [`Self::boxes_for`]. A sheet of which only boxes are known has those.
    pub(crate) fn traced_for(&self, doc: &Document, ids: &[ObjectId]) -> Vec<Arc<Traced>> {
        if self.sheets.is_empty() {
            return Vec::new();
        }
        let sheets = self.sheets_of(&Kin::of(doc).steps(ids));
        let of_sheet = |i: &usize| {
            let ghosts = &self.sheets[*i].ghosts;
            match ghosts.pieces.is_empty() {
                true => (ghosts.boxes.iter())
                    .map(|b| Arc::new(Traced::of_box(*b)))
                    .collect(),
                false => ghosts.pieces.clone(),
            }
        };
        sheets.iter().flat_map(of_sheet).collect()
    }

    /// The boxes on the sheet of `step` as obstacles for a search that keeps
    /// `spacing`.
    pub(crate) fn of_step(&self, step: StepId, spacing: f64) -> Vec<Rect> {
        self.obstacles(&BTreeSet::from([step]), spacing)
    }

    fn obstacles(&self, steps: &BTreeSet<StepId>, spacing: f64) -> Vec<Rect> {
        keep_off(&self.boxes(steps), self.room_mm(), spacing)
    }

    /// The distance for a search by the boxes of objects, which know nothing
    /// of the bridges, mm.
    pub(crate) fn room_mm(&self) -> f64 {
        self.distance_mm + self.beside_mm
    }

    /// Where the alignment cut of each step may not go.
    pub fn no_go(&self) -> NoGo {
        let by = (self.distance_mm - ALIGN_CLEAR_MM).max(0.0);
        let boxes = |i: &usize| {
            self.sheets[*i]
                .ghosts
                .boxes
                .iter()
                .map(|b| b.inflate(by, by))
        };
        NoGo {
            unread: self.unread,
            steps: (self.of.iter())
                .map(|(s, i)| (*s, boxes(i).collect()))
                .collect(),
        }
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
        keep_off(&self.boxes_for(doc, ids), self.room_mm(), spacing)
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
        self.for_kin(&Kin::of(doc), units, as_one)
    }

    fn for_kin(
        &self,
        kin: &Kin,
        units: &[(ObjectId, ObjectId)],
        as_one: bool,
    ) -> EarlierCuts<ObjectId> {
        let mut cuts = EarlierCuts {
            distance: self.room_mm(),
            as_one,
            ..Default::default()
        };
        if self.sheets.is_empty() {
            return cuts;
        }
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
                cuts.pieces.push(self.pieces(&steps));
            }
            cuts.of.insert(unit, list);
        }
        cuts
    }

    /// What of the design is too near to an earlier cut as it is cut, and
    /// whose weeding is.
    /// `outlines` has the ones there are, so only what changed is measured.
    pub(crate) fn found(
        &self,
        doc: &Document,
        facts: &MirrorFacts,
        with: (&Outlines, Knife),
    ) -> Found {
        let knife = with.1;
        let nothing = Lines {
            near: &|_, _, _| true,
            beyond_mm: 0.0,
        };
        if self.sheets.is_empty() {
            return self.found_of((&[], &nothing), &[], |_| None);
        }
        let flip = cut_flip(doc, facts, knife);
        let lies = as_cut(doc, flip.as_ref(), knife);
        let near =
            |around: &Self, id, step| near_as_cut(around, doc, (id, step), flip.as_ref(), with);
        let lines = Lines {
            near: &near,
            beyond_mm: 0.0,
        };
        let name = |id| doc.job.step(id).map(|s| s.name.clone());
        self.found_of((&lies, &lines), &weeding(doc, &lies), name)
    }

    /// [`Around::found`] for what is cut at `lies` with the weeding `zones`,
    /// in steps called `name`. The boxes say what may be too near, the `lines`
    /// whether it is.
    pub(super) fn found_of(
        &self,
        (lies, lines): (&[(ObjectId, StepId, Rect)], &Lines),
        zones: &[Weeding],
        name: impl Fn(StepId) -> Option<String>,
    ) -> Found {
        let mut found = Found {
            distance_mm: self.distance_mm,
            missing: self.missing.clone(),
            unread: self.unread,
            moved: self.moved,
            ..Default::default()
        };
        for (id, step, b) in lies {
            if self.is_near(*step, *b, lines.beyond_mm) && (lines.near)(self, *id, *step) {
                found.too_near.push(*id);
            }
        }
        for zone in zones.iter().filter(|zone| self.is_crossed(zone)) {
            let Some(name) = name(zone.step) else {
                continue;
            };
            if !found.weeding.contains(&name) {
                found.weeding.push(name);
            }
        }
        found
    }

    fn ghosts(&self, step: StepId) -> &[Rect] {
        let sheet = self.of.get(&step).map(|i| &self.sheets[*i]);
        sheet.map_or(&[], |known| known.ghosts.boxes.as_slice())
    }

    fn is_near(&self, step: StepId, b: Rect, beyond_mm: f64) -> bool {
        let distance = self.distance_mm - NEAR_SLACK_MM - beyond_mm;
        self.ghosts(step).iter().any(|g| nearer(b, *g, distance))
    }

    /// Whether the lines `own` come too near to a piece that was cut, or one of
    /// the two lies in what the other encloses. How much further they reach than
    /// what they stand for, and what they may be off, count as nearer.
    pub(super) fn is_near_lines(
        &self,
        step: StepId,
        own: &Traced,
        [beyond_mm, off_mm]: [f64; 2],
    ) -> bool {
        let Some(b) = own.outline.bounds() else {
            return true;
        };
        let sheet = self.of.get(&step).map(|i| &self.sheets[*i].ghosts.pieces);
        sheet.into_iter().flatten().any(|piece| {
            let gap = self.distance_mm + own.tolerance_mm + piece.tolerance_mm
                - NEAR_SLACK_MM
                - beyond_mm
                - off_mm;
            let there = piece.outline.bounds();
            there.is_none_or(|there| nearer(b, there, gap))
                && !own.outline.keeps_apart(&piece.outline, gap)
        })
    }

    /// Whether the line through `points` comes too near to an earlier cut. The
    /// line itself counts, not its box: a warm-up cut may go around a corner.
    pub(super) fn is_on_line(&self, step: StepId, points: &[Point]) -> bool {
        let distance = (self.distance_mm - NEAR_SLACK_MM).max(0.0);
        let near = |g: &Rect| (points.windows(2)).any(|w| line_to_box(w[0], w[1], *g) <= distance);
        self.ghosts(step).iter().any(near)
    }

    /// Whether the weeding `zone` may run over an earlier cut. A box alone is
    /// only its four sides, which lie somewhere around what is cut.
    fn is_crossed(&self, zone: &Weeding) -> bool {
        let distance = self.distance_mm - NEAR_SLACK_MM;
        let inside = zone.cut.inflate(-self.distance_mm, -self.distance_mm);
        self.ghosts(zone.step).iter().any(|g| {
            let within =
                g.x0 > inside.x0 && g.y0 > inside.y0 && g.x1 < inside.x1 && g.y1 < inside.y1;
            nearer(zone.around, *g, distance) && (zone.lines || !within)
        })
    }

    /// How far the whole design moves as one block to be clear of the
    /// earlier cuts of all its sheets. Weeding lines go with it.
    fn shift(
        &self,
        doc: &Document,
        facts: &MirrorFacts,
        area: Rect,
        with: (&Outlines, Knife),
    ) -> Placed {
        let found = self.found(doc, facts, with);
        let knife = with.1;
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

/// The lines that a design or a job cuts, for [`Around::found_of`].
pub(super) struct Lines<'a> {
    /// Whether those of an object in a step are too near
    /// ([`Around::is_near_lines`]). Without any its box counts, which is.
    pub near: &'a dyn Fn(&Around, ObjectId, StepId) -> bool,
    /// How much further the boxes may reach than what they stand for, mm.
    pub beyond_mm: f64,
}

/// Where the alignment cut of a job may not go because of earlier cuts: the
/// boxes on the sheet of each step, as wide as the distance asks for.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NoGo {
    /// Something ticked was not read: it may be anywhere.
    unread: bool,
    steps: BTreeMap<StepId, Vec<Rect>>,
}

impl NoGo {
    /// Both together.
    pub(crate) fn and(mut self, other: Self) -> Self {
        self.unread |= other.unread;
        for (step, boxes) in other.steps {
            self.steps.entry(step).or_default().extend(boxes);
        }
        self
    }

    /// Whether earlier cuts take room on the sheet of `step`, or may.
    pub(crate) fn takes_room(&self, step: StepId) -> bool {
        self.unread || self.steps.get(&step).is_some_and(|b| !b.is_empty())
    }

    /// What lies there for the search of a step on the sheet `area`.
    pub(crate) fn of_step(&self, step: StepId, area: Rect) -> Option<OtherStep> {
        let everywhere = [area.inflate(100.0, 100.0)];
        let boxes = match (self.unread, self.steps.get(&step)) {
            (true, _) => &everywhere[..],
            (false, boxes) => boxes?,
        };
        let ring = |r: &Rect| {
            let corners = [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)];
            corners.map(Point::from).to_vec()
        };
        Some(OtherStep::outlines(boxes.iter().map(ring).collect(), area))
    }
}

/// The sheets of a job of the design `st` that goes to `to`. What was not
/// handed in is read here: call it without the session lock.
pub(crate) fn sheets_of_job(s: &Session, st: &DocState, to: Destination) -> JobSheets {
    let doc = &st.document;
    let Some(at) = on_mat(to, doc) else {
        return JobSheets::new(BTreeMap::new(), Vec::new());
    };
    JobSheets::new(
        needed(doc)
            .map(|step| (step.id, at.key(doc, step)))
            .collect(),
        unread(s, doc, &at).read(),
    )
}

/// What a job of `doc` on `at` lacks of what is ticked for it.
fn unread(s: &Session, doc: &Document, at: &OnMat) -> Reading {
    let mut reading = Reading::default();
    for key in needed(doc).map(|step| at.key(doc, step)) {
        reading.add(s, key, |s, key, ticks| current(s, key, ticks).is_none());
    }
    reading
}

/// Whether a job of the design `st` that goes to `to` can be planned without
/// reading a file: all that is ticked for it was handed in.
pub(crate) fn is_read(s: &Session, st: &DocState, to: Destination) -> bool {
    let doc = &st.document;
    on_mat(to, doc).is_none_or(|at| unread(s, doc, &at).is_empty())
}

/// The steps an object is cut in: its own, and those of what moves with it,
/// which are its projections, its original and its outlines.
#[derive(Debug, Clone)]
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

/// The earlier cuts by the objects of a design, for a preview of what a
/// command would do: it is worked out once for a design and asked in every
/// frame.
#[derive(Debug, Clone)]
pub struct ByObject {
    around: Around,
    kin: Kin,
    as_one: bool,
}

impl ByObject {
    /// `None` while nothing is in the way. It reads no outline.
    pub fn of(s: &Session, st: &DocState) -> Option<Self> {
        let around = Around::of(s, st);
        (!around.is_idle()).then(|| Self {
            around,
            kin: Kin::of(&st.document),
            as_one: flips_as_one(s, &st.document),
        })
    }

    /// As `arrange.auto` has it: `units` are the objects with what each packs
    /// as.
    pub fn for_units(&self, units: &[(ObjectId, ObjectId)]) -> EarlierCuts<ObjectId> {
        self.around.for_kin(&self.kin, units, self.as_one)
    }

    /// Puts into `beside` what `object.place_beside` keeps clear of while it
    /// moves `leaves`.
    pub fn beside(&self, beside: &mut Beside, leaves: &[ObjectId]) {
        beside.earlier = self.around.boxes(&self.kin.steps(leaves));
        beside.earlier_mm = self.around.room_mm();
        beside.as_one = self.as_one;
    }
}

/// The box of each object of `doc` that is cut, where `flip` cuts it.
pub(super) fn as_cut(
    doc: &Document,
    flip: Option<&CutFlip>,
    knife: Knife,
) -> Vec<(ObjectId, StepId, Rect)> {
    let left = left_out(doc);
    let cut = (doc.objects.iter()).filter(|o| o.bridge.is_none() && is_cut(o, &left));
    let boxes = cut.filter_map(|o| Some((o.id, o.step, drawn_bounds(doc, o, knife)?)));
    let mut lies: Vec<(ObjectId, StepId, Rect)> = boxes.collect();
    lies.extend(bridges(doc, &lies));
    for (id, _, b) in &mut lies {
        if let Some(x) = flip.and_then(|f| f.axes.get(id)) {
            *b = Rect::new(2.0 * x - b.x1, b.y0, 2.0 * x - b.x0, b.y1);
        }
    }
    lies
}

/// Whether the lines of the object `id` of `doc` come too near to the pieces of
/// `around` where `flip` cuts them, as [`as_cut`] has their box. A bridge counts
/// by its box.
fn near_as_cut(
    around: &Around,
    doc: &Document,
    (id, step): (ObjectId, StepId),
    flip: Option<&CutFlip>,
    (outlines, knife): (&Outlines, Knife),
) -> bool {
    let object = doc.get(id).filter(|o| o.bridge.is_none());
    let (Some(o), Some(i)) = (object, around.of.get(&step)) else {
        return true;
    };
    let flip = flip.and_then(|f| f.axes.get(&id)).copied();
    let sheet = (&around.sheets[*i], around.distance_mm);
    outlines.is_near((&drawn(doc, o), knife), flip, sheet, |own| {
        around.is_near_lines(step, own, [0.0; 2])
    })
}

/// The box each bridge of `doc` may cut in, between and beside the objects
/// that are cut at `lies`. A pen draws without bridges.
fn bridges(doc: &Document, lies: &[(ObjectId, StepId, Rect)]) -> Vec<(ObjectId, StepId, Rect)> {
    let left = left_out(doc);
    let cut = (doc.objects.iter()).filter(|o| is_cut(o, &left) && !is_drawn(doc, o));
    let boxes = cut.filter_map(|o| {
        let half = o.bridge.as_ref()?.width_mm / 2.0;
        let own = lies.iter().filter(|(_, step, _)| *step == o.step);
        let all = own.map(|(.., b)| *b).reduce(|a, b| a.union(b))?;
        let line = crate::bridge::object::placed_points(o);
        let part = |w: &[[f64; 2]]| {
            let (p, q) = (
                Point::from((w[0][0], w[0][1])),
                Point::from((w[1][0], w[1][1])),
            );
            // It holds nothing further from what is cut than that.
            let (p, q) = clipped(p, q, all.inflate(half, half))?;
            Some(Rect::from_points(p, q).inflate(half, half))
        };
        let b = line.windows(2).filter_map(part).reduce(|a, b| a.union(b))?;
        Some((o.id, o.step, b))
    });
    boxes.collect()
}

/// How far a bridge of `doc` may cut beside the objects it holds, mm.
fn bridges_beside(doc: &Document, knife: Knife) -> f64 {
    if doc.objects.iter().all(|o| o.bridge.is_none()) {
        return 0.0;
    }
    let lies = as_cut(doc, None, knife);
    let at = |id: &ObjectId| lies.iter().find(|(i, ..)| i == id).map(|(.., b)| *b);
    let beside = doc.objects.iter().filter_map(|o| {
        let hosts = o.bridge.as_ref()?.hosts.iter();
        let hosts = hosts.filter_map(at).reduce(|a, b| a.union(b))?;
        let b = at(&o.id)?;
        let x = (hosts.x0 - b.x0).max(b.x1 - hosts.x1);
        Some(x.max((hosts.y0 - b.y0).max(b.y1 - hosts.y1)))
    });
    beside.fold(0.0, f64::max)
}

/// The distance from the line `p` to `q` to the box `b`, 0 when they meet.
fn line_to_box(p: Point, q: Point, b: Rect) -> f64 {
    if clipped(p, q, b).is_some() {
        return 0.0;
    }
    // Two shapes without a bay are nearest at a corner of one of them.
    let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)];
    let line = kurbo::Line::new(p, q);
    let from_box = corners.map(|c| line.nearest(Point::from(c), 1e-9).distance_sq.sqrt());
    let from_line = [p, q].map(|p| {
        let (x, y) = (p.x.clamp(b.x0, b.x1), p.y.clamp(b.y0, b.y1));
        p.distance(Point::new(x, y))
    });
    from_box
        .into_iter()
        .chain(from_line)
        .fold(f64::MAX, f64::min)
}

/// Where a step cuts its weeding.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Weeding {
    step: StepId,
    /// The box of the objects that are cut, without their bridges.
    cut: Rect,
    /// As far as the weeding goes at most.
    around: Rect,
    /// Lines across it too.
    lines: bool,
}

/// The weeding of `doc`, whose objects are cut at `lies`, around what
/// [`flatcraft_path::weed::generate`] puts it around: all of a step, or each
/// object or whole group, where boxes that would touch are one.
pub(super) fn weeding(doc: &Document, lies: &[(ObjectId, StepId, Rect)]) -> Vec<Weeding> {
    let steps: Vec<_> = (doc.job.steps.iter())
        .filter(|s| s.tool == Tool::Blade && s.weed.any())
        .collect();
    let mut all = Vec::new();
    if steps.is_empty() {
        return all;
    }
    let tops = doc.tree().top_of_each();
    let hosts: BTreeMap<ObjectId, &[ObjectId]> = (doc.objects.iter())
        .filter_map(|o| Some((o.id, o.bridge.as_ref()?.hosts.as_slice())))
        .collect();
    let union = |a: Option<Rect>, b: Rect| Some(a.map_or(b, |a| a.union(b)));
    for step in steps {
        let own: Vec<_> = lies.iter().filter(|(_, s, _)| *s == step.id).collect();
        let objects = own.iter().filter(|(id, ..)| !hosts.contains_key(id));
        // Lines without a box always go across all of it.
        let each = step.weed.per_object && step.weed.weed_box;
        let unit = |id: &ObjectId| each.then(|| tops.get(id).copied().unwrap_or(*id));
        let mut units: BTreeMap<Option<ObjectId>, (Option<Rect>, Option<Rect>)> = BTreeMap::new();
        for (id, _, b) in objects {
            let (cut, with) = units.entry(unit(id)).or_default();
            (*cut, *with) = (union(*cut, *b), union(*with, *b));
        }
        for (id, _, b) in &own {
            // What a bridge holds together may be cut as one piece.
            let hosts = hosts.get(id).copied().unwrap_or_default();
            let held = own.iter().filter(|(host, ..)| hosts.contains(host));
            let piece = held.fold(*b, |all, (.., b)| all.union(*b));
            for host in hosts {
                if let Some((_, with)) = units.get_mut(&unit(host)) {
                    *with = union(*with, piece);
                }
            }
        }
        let margin = step.weed.margin_mm;
        let units: Vec<(Rect, Rect)> = units.into_values().filter_map(|(a, b)| a.zip(b)).collect();
        for around in merge_groups(units.iter().map(|(_, with)| *with).collect(), margin) {
            let in_it = |b: &&(Rect, Rect)| around.union(b.1) == around;
            let cut = units.iter().filter(in_it).map(|(cut, _)| *cut);
            all.extend(cut.reduce(|a, b| a.union(b)).map(|cut| Weeding {
                step: step.id,
                cut,
                around: around.inflate(margin, margin),
                lines: step.weed.lines != WeedLines::Off,
            }));
        }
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
/// ticked, and nothing was that does not count any more.
pub fn found(s: &Session, st: &DocState) -> Option<Found> {
    let around = Around::of(s, st);
    if around.says_nothing() {
        return None;
    }
    let doc = &st.document;
    let knife = crate::commands::knife_for(&s.profiles, &doc.job.plotter_id);
    let facts = MirrorFacts::from_session(doc, s);
    Some(around.found(doc, &facts, (&s.outlines, knife)))
}

/// [`found`] for each sheet the design `st` is cut from, by what is ticked
/// there; empty while it is off.
pub fn found_on_each(s: &Session, st: &DocState) -> Vec<(SheetKey, Found)> {
    let Some(at) = switched_on(s, st) else {
        return Vec::new();
    };
    let doc = &st.document;
    let mut steps: Vec<(SheetKey, Vec<StepId>)> = Vec::new();
    for step in needed(doc) {
        let key = at.key(doc, step);
        match steps.iter_mut().find(|(k, _)| *k == key) {
            Some((_, own)) => own.push(step.id),
            None => steps.push((key, vec![step.id])),
        }
    }
    let knife = crate::commands::knife_for(&s.profiles, &doc.job.plotter_id);
    let facts = MirrorFacts::from_session(doc, s);
    let flip = cut_flip(doc, &facts, knife);
    let lies = as_cut(doc, flip.as_ref(), knife);
    let zones = weeding(doc, &lies);
    let near = |around: &Around, id, step| {
        let with = (&s.outlines, knife);
        near_as_cut(around, doc, (id, step), flip.as_ref(), with)
    };
    let lines = Lines {
        near: &near,
        beyond_mm: 0.0,
    };
    let name = |id| doc.job.step(id).map(|s| s.name.clone());
    let one = |(key, steps): (SheetKey, Vec<StepId>)| {
        let own = steps.into_iter().map(|step| (step, key.clone()));
        let known = |key: &SheetKey, ticks: &super::Sheet| current(s, key, ticks);
        let around = Around::over(own, |key| sheet(s, key), known);
        let found = around.found_of((&lies, &lines), &zones, name);
        (key, found)
    };
    steps.into_iter().map(one).collect()
}

/// How the job of the design `st` is mirrored, when that cuts one of its
/// objects at another place than the design has it. One that flips on the spot
/// is none.
pub fn cut_elsewhere(s: &Session, st: &DocState) -> Option<Mirror> {
    let doc = &st.document;
    let knife = crate::commands::knife_for(&s.profiles, &doc.job.plotter_id);
    let flip = cut_flip(doc, &MirrorFacts::from_session(doc, s), knife)?;
    let (here, there) = (as_cut(doc, None, knife), as_cut(doc, Some(&flip), knife));
    let moved = here.iter().zip(&there);
    // Less than that nobody sees.
    (moved.into_iter())
        .any(|((.., a), (.., b))| (a.x0 - b.x0).abs() > 0.1)
        .then_some(flip.mirror)
}

impl Found {
    /// What was not looked at, in sentences.
    pub fn not_known(&self) -> Vec<String> {
        let moved = self.moved.then(|| super::MOVED.to_string());
        let missing = self.missing.iter().map(|why| not_known(why));
        let unread = self.unread.then(|| {
            "The outlines of the earlier cuts are not read yet, so I cannot say whether the design lies on one."
                .to_string()
        });
        moved.into_iter().chain(missing).chain(unread).collect()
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

    /// The objects called `names` that are too near, in a sentence; without a
    /// name it is the job.
    pub(crate) fn of_objects(&self, names: &[&str]) -> String {
        let (what, lie, are) = match names.len() {
            0 => ("This job".to_string(), "lies", "is"),
            1 => (crate::report::names(names), "lies", "is"),
            _ => (crate::report::names(names), "lie", "are"),
        };
        let mm = crate::report::mm(self.distance_mm);
        format!("{what} {lie} on an earlier cut or {are} nearer to one than {mm}.")
    }

    /// All there is to say before the cut, in sentences; `name` knows the
    /// objects.
    pub fn said<'a>(&self, name: impl Fn(ObjectId) -> Option<&'a str>) -> Vec<String> {
        let names: Vec<&str> = self.too_near.iter().filter_map(|id| name(*id)).collect();
        let near = (!self.too_near.is_empty()).then(|| self.of_objects(&names));
        let near = near.into_iter().chain(self.of_weeding());
        let warm_up = self.warm_up.then(|| {
            let mm = crate::report::mm(self.distance_mm);
            format!("The warm-up cut of this job lies on an earlier cut or is nearer to one than {mm}. Cancel the job and send it again, then FlatCraft looks for another spot.")
        });
        near.chain(warm_up).chain(self.not_known()).collect()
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

/// All there is to say of the design `st` before it is cut where it goes.
pub(crate) fn said(s: &Session, st: &DocState) -> Vec<String> {
    let name = |id| st.document.get(id).map(|o| o.name.as_str());
    found(s, st).map_or_else(Vec::new, |found| found.said(name))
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
    let places = answers(id)
        || matches!(
            id,
            "document.check" | "tools.offset_series" | "job.preview" | "job.simulate"
        );
    let changes = || crate::registry::get(id).is_some_and(|c| c.mutates_document());
    (places || changes()).then_some(places)
}

/// Whether a caller without the session lock runs the command `id` with
/// [`crate::unlocked::execute`], which reads the earlier cuts first.
pub fn may_read(id: &str) -> bool {
    reads(id).is_some()
}

/// Whether the answer of the command `id` says how the design lies to the
/// earlier cuts: those that place objects or make them larger.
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
                | "object.move"
                | "object.copies"
                | "object.circular_copies"
                | "object.text"
                | "object.add_basic_shape"
                | "object.scale"
                | "object.offset"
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
    let with = (&s.outlines, crate::commands::knife_of(s));
    Ok(around.shift(doc, &facts, area, with))
}

// ------------------------------------------------------------------ the cut list

/// What earlier cuts take on the sheet of designs that are cut together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OnSheet {
    /// The boxes of all sheets the designs are cut from: a piece is a whole
    /// design with all its steps.
    pub boxes: Vec<Rect>,
    /// The lines in those boxes, as [`Ghosts::rings`].
    pub rings: Vec<Vec<Point>>,
    /// The sheets those boxes are on.
    pub taken: Vec<SheetKey>,
    /// The least distance to them, mm.
    pub distance_mm: f64,
    /// As [`Around::missing`].
    pub missing: Vec<String>,
    /// As [`Around::moved`].
    pub moved: bool,
    /// What was set for each sheet when it was read, off or on, each once.
    pub read_for: Vec<(SheetKey, super::Sheet)>,
    /// Why there is no sheet to ask about, as [`super::key`] says it.
    pub why_not: Option<String>,
}

impl OnSheet {
    /// What takes nothing.
    pub const NOTHING: Self = Self {
        boxes: Vec::new(),
        rings: Vec::new(),
        taken: Vec::new(),
        distance_mm: 0.0,
        missing: Vec::new(),
        moved: false,
        read_for: Vec::new(),
        why_not: None,
    };

    /// Whether it is still set in `s` as it was read: another window may have
    /// changed the ticks, the distance or the switch since. What does not
    /// count any more takes no room, whether it is forgotten or not.
    pub fn is_current(&self, s: &Session) -> bool {
        let same = |(key, was): &(SheetKey, super::Sheet)| {
            let now = super::Sheet {
                moved: was.moved,
                ..sheet(s, key)
            };
            now == *was || !(now.on || was.on)
        };
        self.read_for.iter().all(same)
    }

    /// Reads it for `picks`; nothing while it is off for their machine, on a
    /// roll and without a tick. Slow: call it without the session lock.
    pub fn read(s: &Session, picks: &[Pick]) -> Self {
        let mut reading = Reading::default();
        let (keys, why_not) = sheets_of_picks(s, picks);
        let mut own = Self {
            why_not,
            ..Self::NOTHING
        };
        for key in keys {
            let ticks = sheet(s, &key);
            if ticks.on {
                own.distance_mm = ticks.distance_mm;
                own.moved |= ticks.moved;
                reading.add(s, key.clone(), |_, _, _| true);
            }
            own.read_for.push((key, ticks));
        }
        for known in reading.read() {
            own.take(&known.key, &known.ghosts);
        }
        own
    }

    /// Adds what is cut on the sheet `key`.
    fn take(&mut self, key: &SheetKey, ghosts: &Ghosts) {
        if !ghosts.boxes.is_empty() {
            self.taken.push(key.clone());
        }
        self.boxes.extend(&ghosts.boxes);
        self.rings.extend(ghosts.rings.iter().cloned());
        for why in &ghosts.missing {
            if !self.missing.contains(why) {
                self.missing.push(why.clone());
            }
        }
    }
}

/// The sheets `picks` are cut from, each once, and why one of them has none,
/// as [`super::key`] says it.
pub(crate) fn sheets_of_picks(s: &Session, picks: &[Pick]) -> (Vec<SheetKey>, Option<String>) {
    let (mut keys, mut why_not) = (Vec::new(), None);
    for pick in picks.iter().filter(|p| p.count > 0) {
        let job = &pick.entry.job;
        let to = s.destination_of(pick.entry.machine.as_ref(), &job.plotter_id);
        let to = to.map_err(super::reason);
        let at = match to.and_then(|to| OnMat::of(to, job)) {
            Ok(at) => at,
            Err(why) => {
                why_not.get_or_insert(why);
                continue;
            }
        };
        let mut doc = (*pick.design).clone();
        doc.job = job.clone();
        let left = left_out(&doc);
        let cut = |o: &&flatcraft_core::document::Object| is_cut(o, &left);
        let used: BTreeSet<StepId> = doc.objects.iter().filter(cut).map(|o| o.step).collect();
        for step in doc.job.steps.iter().filter(|s| used.contains(&s.id)) {
            let key = at.key(&doc, step);
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    (keys, why_not)
}
