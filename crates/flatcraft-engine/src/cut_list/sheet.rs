//! One sheet from many designs: every ticked design, as often as its number
//! says, packed into the cutting area as one document.
//!
//! A piece is a whole design with all its steps. It moves, and turns by 90
//! degrees, as one, so it is cut as it would be alone. What is not cut but
//! shapes a cut (a skipped front of a "Visible outline", the original of an
//! outline) comes along in every piece.
//!
//! The mirror flips a job when it is made, not here. The room of a piece
//! holds it both ways.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use flatcraft_core::document::{
    CutMode, Document, GroupId, JobSettings, KeepMode, Mirror, Object, ObjectId, Step, StepId, Tool,
};
use flatcraft_core::nodes::GroupNode;
use flatcraft_device::PlotterProfile;
use flatcraft_path::weed::MERGE_GAP_MM;
use kurbo::Rect;

use super::ticks::Row;
use super::{Entry, MAX_COUNT, fits};
use crate::clipboard::{Clipboard, insert};
use crate::cutgeom::{Knife, loose_object_bounds};
use crate::earlier::around::{OnSheet, not_known};
use crate::mirror::{CutFlip, MirrorFacts, cut_flip, flip_units};
use crate::offset::links::{is_cut, left_out};
use crate::placement::{AUTO_TURN_DEG, FRAME_FIT_MM, PackItem, keep_off, pack, pack_as_one};
use crate::session::{CommandError, Session};
use crate::start::{ahead_mm, blade_steps, bridges_out, drawn_bounds, largest, written_as_layout};

/// The most pieces of one job.
pub const MAX_PIECES: u32 = MAX_COUNT;

/// The distance between two pieces a person may choose, mm.
pub const GAP_MM: std::ops::RangeInclusive<f64> = 0.0..=100.0;

/// Lines nearer than this may count as one where shapes are united, covered
/// or held by a bridge, mm. Pieces of such designs keep it whatever the gap.
const APART_MM: f64 = 0.1;

const NOTHING: &str = "No design is ticked, so there is nothing to cut.";

pub(super) const CHANGED: &str = "Something these designs are cut with changed while they were packed, so nothing was sent. Cut them together again.";

const STEPS_PART: &str = "Whole layout mirrors only some of the steps here, so the steps of a design would no longer meet. Set Mirror to Each group in place in Prepare and put the designs on the cut list again, or cut one piece at a time.";

/// A ticked design and how many pieces of it are wanted.
#[derive(Debug, Clone)]
pub struct Pick {
    /// The head of an entry, or of a job under Recent
    /// ([`crate::jobs::stored::design_head`]).
    pub entry: Entry,
    /// As [`super::store::design`] or [`crate::jobs::stored::design`] gives
    /// it, without its shapes.
    pub design: Arc<Document>,
    pub count: u32,
    /// `entry` is that of a job under Recent: its id is the job's record.
    pub recent: bool,
}

impl Pick {
    /// The row of the list that this is.
    pub fn row(&self) -> Row {
        match self.recent {
            true => Row::Recent(self.entry.id.0.clone()),
            false => Row::Entry(self.entry.id.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The least distance between two pieces.
    pub gap_mm: f64,
    /// A piece may turn by 90 degrees when that saves room.
    pub may_turn: bool,
    /// What earlier cuts take on the sheet: [`OnSheet::read`] reads it.
    pub earlier: OnSheet,
}

/// The packed designs.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub document: Document,
    /// How many pieces of each design are on the sheet, without zeros.
    pub placed: Vec<(Row, u32)>,
    /// How many found no room and fit on another sheet, without zeros.
    pub left: Vec<(Row, u32)>,
    /// The designs that fit on no sheet of this size.
    pub too_large: Vec<TooLarge>,
    /// The size of the box around everything that is cut.
    pub used_mm: (f64, f64),
    /// The objects of each piece in `document`.
    pub pieces: Vec<(Row, Vec<ObjectId>)>,
    /// What opening the designs said, such as shapes this computer cannot
    /// make as they were.
    pub warnings: Vec<String>,
    /// The first design, and what the designs have in common. The job is
    /// cut only while the sheet still has it ([`Sheet::still_as_compared`]).
    pub(super) first: Entry,
    compared: fits::Facts,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TooLarge {
    pub row: Row,
    /// The size of what is cut.
    pub size_mm: (f64, f64),
    /// The room there is for it.
    pub free_mm: (f64, f64),
    pub why: NoRoom,
}

/// Why a design fits on no sheet, which says what to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoRoom {
    /// It is too large either way round.
    Size,
    /// It fits turned, and the person switched turning off.
    TurningOff,
    /// It would fit turned, but each of its parts is mirrored in its place.
    PartsInPlace,
    /// It would fit turned, but the mirror leaves some of its steps as they
    /// are.
    StepsApart,
    /// What is cut fits. Something else in it, such as a skipped object or a
    /// bridge, reaches further.
    NotCut,
}

impl TooLarge {
    /// What the person reads about the design `name`: its size, the room
    /// there is and what to do.
    pub fn text(&self, name: &str) -> String {
        const AGAIN: &str = "and put it on the cut list again";
        // Rounded away from each other, so a size never looks as if it fits.
        let size = |(w, h): (f64, f64), round: fn(f64) -> f64| {
            let tenth = |mm: f64| round(mm * 10.0) / 10.0;
            format!("{} x {} mm", tenth(w), tenth(h))
        };
        let is = size(self.size_mm, |v| (v - 1e-3).ceil());
        let free = size(self.free_mm, |v| (v + 1e-3).floor());
        let turned = format!(
            "{name} is {is} and there is room for {free}, so it fits only when it is turned."
        );
        match self.why {
            NoRoom::Size => format!(
                "{name} is too large: {is}, and there is room for {free}. Make it smaller in Layout, or pick a larger mat or a wider roll in Prepare, {AGAIN}."
            ),
            NoRoom::TurningOff => format!("{turned} Turn on May turn the pieces."),
            NoRoom::PartsInPlace => format!(
                "{turned} FlatCraft can't turn it, because its parts are each mirrored in place. Make all of it one group or turn it by 90 degrees in Layout, {AGAIN}."
            ),
            NoRoom::StepsApart => format!(
                "{turned} FlatCraft can't turn it, because only some of its steps are mirrored. Turn it by 90 degrees in Layout, {AGAIN}."
            ),
            NoRoom::NotCut => format!(
                "{name} cuts {is} and there is room for {free}, but something in it that is not cut, or a bridge, reaches further. Make that smaller or delete it in Layout, {AGAIN}."
            ),
        }
    }
}

/// What every design of the sheet is cut with.
struct Setup {
    job: JobSettings,
    plotter: PlotterProfile,
    knife: Knife,
}

/// A design ready to be put on the sheet.
struct Piece {
    lies: Laid,
    /// By 90 degrees, when it may.
    turned: Option<Laid>,
    /// The size of what is cut.
    size: (f64, f64),
    /// Why no sheet has room for it, if so.
    no_room: Option<NoRoom>,
}

/// A design one way round.
struct Laid {
    clip: Clipboard,
    /// The room it needs.
    room: Rect,
}

/// Packs `picks` onto one sheet. `s` is a private session; its open designs
/// do not matter. Slow: call it without the session lock.
///
/// Refused when the designs do not fit together ([`fits`]), with more than
/// [`MAX_PIECES`] pieces, and when a piece would be cut otherwise than alone.
pub fn join(s: &Session, picks: &[Pick], o: Options) -> Result<Sheet, CommandError> {
    if !GAP_MM.contains(&o.gap_mm) {
        return Err(CommandError::InvalidParams(
            "the distance between pieces must be from 0 to 100 mm".into(),
        ));
    }
    let refused = |why: &str| CommandError::Refused(why.into());
    let picks: Vec<&Pick> = picks.iter().filter(|p| p.count > 0).collect();
    let Some(first) = picks.first() else {
        return Err(refused(NOTHING));
    };
    let wanted: u64 = picks.iter().map(|p| u64::from(p.count)).sum();
    if wanted > u64::from(MAX_PIECES) {
        return Err(CommandError::Refused(format!(
            "At most {MAX_PIECES} pieces go into one job."
        )));
    }
    let compared = fit_together(s, first, &picks)?;
    let setup = Setup::of(s, &picks)?;

    let mut warnings = Vec::new();
    let mut links = 0;
    let mut designs = Vec::new();
    for pick in &picks {
        designs.push(setup.design(s, pick, &mut links, &mut warnings)?);
    }
    let named = || picks.iter().map(|p| p.entry.name.as_str()).zip(&designs);
    if let Some(why) = held_by_another(&named().collect::<Vec<_>>()) {
        return Err(CommandError::Refused(why));
    }
    let facts = match written_as_layout(&setup.plotter) {
        true => MirrorFacts::default(),
        false => MirrorFacts::from_session(&designs[0], s),
    };
    if wanted > 1 && facts.choice == Some(Mirror::Layout) && parts_steps(&setup.job, &facts) {
        return Err(refused(STEPS_PART));
    }

    let (area, reach) = setup.area(s, &first.entry, &designs, &facts)?;
    let as_one = flips_as_one(&facts) || setup.one_weeding(&designs);
    let gap = setup.gap(o.gap_mm, &designs);
    let pieces: Vec<Piece> = (designs.into_iter())
        .map(|design| setup.piece(design, &facts, o.may_turn, area))
        .collect::<Result<_, _>>()?;

    let mut items = Vec::new();
    let mut too_large = Vec::new();
    for (i, (pick, piece)) in picks.iter().zip(&pieces).enumerate() {
        if let Some(why) = piece.no_room {
            too_large.push(TooLarge {
                row: pick.row(),
                size_mm: piece.size,
                free_mm: (area.width(), area.height()),
                why,
            });
            continue;
        }
        items.extend((0..pick.count).map(|n| PackItem {
            key: (i, n),
            bounds: piece.lies.room,
            turned: piece.turned.as_ref().map(|t| t.room.size().to_vec2()),
        }));
    }
    // What the weeding and a bridge need beside a piece is room it takes.
    let (earlier, distance) = (&o.earlier.boxes, o.earlier.distance_mm + reach);
    let packing = match (earlier.is_empty(), as_one) {
        (true, _) => pack(&items, &[], area, gap),
        (_, false) => pack(&items, &keep_off(earlier, distance, gap), area, gap),
        // The pieces change sides, or lines are cut across all of them.
        (_, true) => pack_as_one(&items, &[], area, gap, (earlier, distance), false),
    };
    warnings.extend(o.earlier.missing.iter().map(|why| not_known(why)));
    let mut spots = packing.placed;
    spots.sort_by_key(|p| p.key);

    let mut document = Document::new(setup.job.clone());
    let mut on_sheet = Vec::new();
    for spot in &spots {
        let (i, _) = spot.key;
        let piece = &pieces[i];
        let laid = match &piece.turned {
            Some(turned) if spot.turned => turned,
            _ => &piece.lies,
        };
        let to = piece.lies.room.origin() + spot.delta;
        let ids = insert(
            &mut document,
            &laid.clip,
            to - laid.room.origin(),
            None,
            false,
        )
        .leaves;
        // `insert` keeps the links inside one piece only.
        for (id, from) in ids.iter().zip(&laid.clip.content.objects) {
            if let Some(o) = document.get_mut(*id) {
                o.link_group = from.link_group;
            }
        }
        on_sheet.push((picks[i].row(), ids));
    }
    document.dissolve_lonely_groups();
    crate::offset::follow::follow(&mut document);
    let bridges: Vec<ObjectId> = (document.objects.iter())
        .filter(|o| o.bridge.is_some())
        .map(|o| o.id)
        .collect();
    for id in bridges {
        crate::bridge::follow::record(&mut document, id, None);
    }

    let count = |keys: &mut dyn Iterator<Item = (usize, u32)>| {
        let mut n = vec![0; picks.len()];
        keys.for_each(|(i, _)| n[i] += 1);
        let ids = picks.iter().map(|p| p.row());
        ids.zip(n).filter(|(_, n)| *n > 0).collect()
    };
    let sheet = Sheet {
        placed: count(&mut spots.iter().map(|p| p.key)),
        left: count(&mut packing.did_not_fit.iter().copied()),
        too_large,
        used_mm: cut_box(&document, setup.knife).map_or((0.0, 0.0), |b| (b.width(), b.height())),
        pieces: on_sheet,
        warnings,
        first: first.entry.clone(),
        compared,
        document,
    };
    sheet.still_as_compared(s)?;
    Ok(sheet)
}

impl Sheet {
    /// Refuses when the settings the sheet is cut with do not come to what
    /// was compared any more. They are not those of the first design alone:
    /// typed values can be another one's ([`Setup::of`]).
    pub(super) fn still_as_compared(&self, s: &Session) -> Result<(), CommandError> {
        let own = Entry {
            job: self.document.job.clone(),
            ..self.first.clone()
        };
        let now = fits::facts(s, &own).map_err(CommandError::Refused)?;
        match fits::differs(&self.compared, &now) {
            Some(_) => Err(CommandError::Refused(CHANGED.into())),
            None => Ok(()),
        }
    }

    /// The sheet for the Layout workspace: the loose parts of each piece are
    /// one group, so it moves as one. Not where a group changes the cut:
    /// with one weed box per object, and mirrored in place.
    pub fn for_layout(self) -> Document {
        let mut doc = self.document;
        let by_group = doc.job.mirror == Some(Mirror::EachGroup)
            || (doc.job.steps.iter()).any(|s| s.weed.any() && s.weed.per_object);
        if by_group {
            return doc;
        }
        // `Document::group` looks through the whole sheet for each group.
        let tops = doc.tree().top_of_each();
        let taken: BTreeSet<String> = doc.groups.iter().map(|g| g.name.clone()).collect();
        let mut names = (1..).map(|n| format!("Group {n}"));
        let mut parents: BTreeMap<ObjectId, ObjectId> = BTreeMap::new();
        let mut added = Vec::new();
        for (_, ids) in &self.pieces {
            let units: BTreeSet<ObjectId> = ids.iter().map(|id| tops[id]).collect();
            if units.len() < 2 {
                continue;
            }
            let id = doc.take_id();
            parents.extend(units.into_iter().map(|unit| (unit, id)));
            added.push(GroupNode {
                id,
                name: names.find(|n| !taken.contains(n)).unwrap_or_default(),
                parent: None,
                rotation_deg: 0.0,
                auto_arrange: None,
                projection: None,
            });
        }
        for o in &mut doc.objects {
            o.parent = o.parent.or_else(|| parents.get(&o.id).copied());
        }
        for g in &mut doc.groups {
            g.parent = g.parent.or_else(|| parents.get(&g.id).copied());
        }
        doc.groups.extend(added);
        doc
    }
}

/// What `picks` have in common with `first`, one of them. Refuses designs
/// that cannot be cut in one job.
fn fit_together(s: &Session, first: &Pick, picks: &[&Pick]) -> Result<fits::Facts, CommandError> {
    let facts = |pick: &Pick| fits::facts(s, &pick.entry).map_err(CommandError::Refused);
    let common = facts(first)?;
    for pick in picks {
        if let Some(why) = fits::differs(&common, &facts(pick)?) {
            return Err(CommandError::Refused(why));
        }
        if pick.design.job.steps.len() != pick.entry.job.steps.len() {
            return Err(CommandError::Failed(format!(
                "The design of {} on the cut list is damaged. Put it on the cut list again.",
                pick.entry.name
            )));
        }
    }
    Ok(common)
}

/// Why the bridges of one design would hold on to the sheet another one
/// keeps, in the same step; `None` when none does. A bridge that lies inside
/// its own design would not reach that sheet; it is refused all the same,
/// since a design cut in two jobs is never cut wrong.
fn held_by_another(designs: &[(&str, &Document)]) -> Option<String> {
    let steps_with = |doc: &Document, what: fn(&Object) -> bool| -> Vec<StepId> {
        let left = left_out(doc);
        // A pen draws without bridges and keeps no sheet.
        let blade = |o: &Object| (doc.job.step(o.step)).is_some_and(|s| s.tool == Tool::Blade);
        let own = (doc.objects.iter()).filter(|o| is_cut(o, &left) && blade(o) && what(o));
        own.map(|o| o.step).collect()
    };
    let keeps = |doc| steps_with(doc, |o| o.bridge.is_none() && o.keep != KeepMode::Pieces);
    let all: Vec<_> = (designs.iter())
        .map(|(name, doc)| (*name, keeps(doc), steps_with(doc, |o| o.bridge.is_some())))
        .collect();
    all.iter().find_map(|(bridged, own_sheet, bridges)| {
        let (frame, ..) = all.iter().find(|(_, sheet, _)| {
            (sheet.iter()).any(|step| bridges.contains(step) && !own_sheet.contains(step))
        })?;
        Some(format!(
            "{frame} keeps the sheet around its shapes, and next to it the bridges of {bridged} would hold on to that sheet. Cut the two in separate jobs."
        ))
    })
}

/// Whether the whole sheet flips across its middle when it is cut.
fn flips_as_one(facts: &MirrorFacts) -> bool {
    facts.choice == Some(Mirror::Layout) && !facts.mirrored().is_empty()
}

/// Whether two steps of `job` that may lie on one sheet are not flipped
/// alike.
fn parts_steps(job: &JobSettings, facts: &MirrorFacts) -> bool {
    let flipped = facts.mirrored();
    let steps: Vec<_> = (job.steps.iter())
        .map(crate::sheet::OnSheet::of_run)
        .collect();
    let flips = |i: usize| flipped.contains(&job.steps[i].id);
    (0..steps.len()).any(|own| {
        let here = crate::sheet::on_the_sheet_of(&steps, own);
        (here.iter().enumerate()).any(|(i, here)| *here && flips(i) != flips(own))
    })
}

/// The box of what is cut of `doc`.
fn cut_box(doc: &Document, knife: Knife) -> Option<Rect> {
    let left = left_out(doc);
    (doc.objects.iter())
        .filter(|o| o.bridge.is_none() && is_cut(o, &left))
        .filter_map(|o| drawn_bounds(doc, o, knife))
        .reduce(|a, b| a.union(b))
}

/// The room of each visible object of `doc`, cut or not, as it lies and as
/// `flip` cuts it.
fn rooms(doc: &Document, flip: Option<&CutFlip>, knife: Knife) -> BTreeMap<ObjectId, Rect> {
    let left = left_out(doc);
    let room = |o: &Object| {
        let b = match is_cut(o, &left) {
            true => drawn_bounds(doc, o, knife),
            // It covers with all it paints.
            false => loose_object_bounds(o),
        }?;
        let axis = flip.filter(|f| f.mirror == Mirror::EachGroup);
        Some(match axis.and_then(|f| f.axes.get(&o.id)) {
            Some(x) => b.union(Rect::new(2.0 * x - b.x1, b.y0, 2.0 * x - b.x0, b.y1)),
            None => b,
        })
    };
    let visible = doc.objects.iter().filter(|o| o.visible);
    visible.filter_map(|o| Some((o.id, room(o)?))).collect()
}

/// Refuses a piece of `doc`, whose visible objects have the rooms `rooms`,
/// that is not cut the same once it is turned, and says why. The mirror comes after the turn, so what
/// it flips ends up turned the other way round than the places of the parts.
/// That is the same design only when all of it flips as one.
fn may_turn(
    doc: &Document,
    rooms: &BTreeMap<ObjectId, Rect>,
    flip: Option<&CutFlip>,
    facts: &MirrorFacts,
) -> Result<(), NoRoom> {
    let Some(flip) = flip else {
        return Ok(());
    };
    if flip.mirror == Mirror::Layout {
        return match parts_steps(&doc.job, facts) {
            true => Err(NoRoom::StepsApart),
            false => Ok(()),
        };
    }
    let units = flip_units(doc);
    let of_all: BTreeSet<ObjectId> = rooms.keys().map(|id| units[id]).collect();
    if of_all.len() > 1 {
        return Err(NoRoom::PartsInPlace);
    }
    match rooms.keys().all(|id| flip.axes.contains_key(id)) {
        true => Ok(()),
        false => Err(NoRoom::StepsApart),
    }
}

impl Setup {
    /// The settings of the first of `picks`, with the preset the designs
    /// were compared with.
    fn of(s: &Session, picks: &[&Pick]) -> Result<Self, CommandError> {
        let entry = &picks[0].entry;
        let machine = entry.machine.as_ref();
        let plotter = s.destination_of(machine, &entry.job.plotter_id)?.plotter;
        let mut job = entry.job.clone();
        job.plotter_id = plotter.id.clone();
        // Values typed for another blade are said, whichever design has them.
        // What a step is cut with is equal, so only the words change. It all
        // comes from one design: with a blade setting of one and passes of
        // another, the open values could come from other cuts than either's.
        for (i, step) in job.steps.iter_mut().enumerate() {
            let said = (picks.iter())
                .map(|p| &p.entry.job.steps[i])
                .find(|own| s.values_note(own, &plotter, machine).1.is_some());
            if let Some(own) = said {
                let first = step.clone();
                *step = Step {
                    id: first.id,
                    name: first.name,
                    note: first.note,
                    colour: first.colour,
                    material_colour: first.material_colour,
                    strategy: first.strategy,
                    weed: first.weed,
                    mat_stays_loaded: first.mat_stays_loaded,
                    pause_before: first.pause_before,
                    ..own.clone()
                };
            }
        }
        Ok(Self {
            knife: crate::commands::knife_of_plotter(&plotter),
            job,
            plotter,
        })
    }

    /// The design of `pick` with its shapes and the steps of the sheet.
    /// `links` is the last set of linked copies on the sheet: each object
    /// gets one, so the pieces of an entry share their shapes.
    fn design(
        &self,
        s: &Session,
        pick: &Pick,
        links: &mut u64,
        warnings: &mut Vec<String>,
    ) -> Result<Document, CommandError> {
        let mut doc = (*pick.design).clone();
        let blade = crate::commands::object::limit_offset_in(&s.profiles, &doc.job.plotter_id);
        let name = &pick.entry.name;
        let notes = crate::commands::project::rebuild_loaded(&mut doc, &[], blade, name)?;
        warnings.extend(notes.warnings.iter().map(|w| format!("{name}: {w}")));

        let steps: BTreeMap<StepId, StepId> = (doc.job.steps.iter())
            .zip(&self.job.steps)
            .map(|(own, sheet)| (own.id, sheet.id))
            .collect();
        let mut sets: BTreeMap<GroupId, GroupId> = BTreeMap::new();
        for o in &mut doc.objects {
            o.step = steps.get(&o.step).copied().unwrap_or(o.step);
            // An outline follows its original and is never linked.
            if o.offset.is_some() {
                continue;
            }
            let mut new = || {
                *links += 1;
                GroupId(*links)
            };
            o.link_group = Some(match o.link_group {
                Some(own) => *sets.entry(own).or_insert_with(new),
                None => new(),
            });
        }
        doc.job = self.job.clone();
        Ok(doc)
    }

    /// Where the pieces go: the cutting area, less what the weed cuts, the
    /// blade holder and a mirrored bridge need beside them. Also how far
    /// something is cut beside a piece.
    fn area(
        &self,
        s: &Session,
        entry: &Entry,
        designs: &[Document],
        facts: &MirrorFacts,
    ) -> Result<(Rect, f64), CommandError> {
        let (job, first) = (&self.job, &designs[0]);
        let plotter = s.plotter_of_job(first, &self.plotter, entry.machine.as_ref());
        let (media, _) = crate::commands::effective_media(&plotter, job)?;
        let area = plotter
            .cutting_area_for(&media.id, job.roll_width_mm)
            .ok_or_else(|| CommandError::Failed("the mat has no cutting area".into()))?;
        let blades = blade_steps(first);
        let margin = (blades.iter())
            .filter(|step| step.weed.any())
            .map(|step| step.weed.margin_mm)
            .reduce(f64::max);
        let ahead = ahead_mm(first, &plotter);
        let (area, inset) = match largest(&plotter, job, !blades.is_empty()) {
            // Its place on the roll follows from its size.
            Some(most) => {
                let width = area.width().min(most.width_mm);
                let height = area.height().min(most.height_mm);
                let area = Rect::from_origin_size(area.origin(), (width, height));
                (area, margin.map_or(0.0, |mm| mm + ahead))
            }
            None => (area, margin.unwrap_or(0.0) + ahead),
        };
        // The sheet flips across the middle of its shapes. Their bridges
        // may stick out, on the other side then.
        let mut out = 0.0_f64;
        if flips_as_one(facts) {
            for design in designs {
                if let Some(b) = cut_box(design, self.knife) {
                    out = out.max(bridges_out(design, &left_out(design), b).x);
                }
            }
        }
        let (x, y) = (inset + out, inset);
        let area = Rect::new(
            area.x0 + x,
            area.y0 + y,
            (area.x1 - x).max(area.x0 + x),
            (area.y1 - y).max(area.y0 + y),
        );
        let beside = designs.iter().filter_map(|design| {
            let b = cut_box(design, self.knife)?;
            let out = bridges_out(design, &left_out(design), b);
            Some(out.x.max(out.y))
        });
        Ok((area, margin.unwrap_or(0.0) + beside.fold(0.0, f64::max)))
    }

    /// Whether a step cuts one weed box, or its lines, around all pieces.
    fn one_weeding(&self, designs: &[Document]) -> bool {
        let mut steps = blade_steps(&designs[0]).into_iter();
        steps.any(|s| s.weed.any() && !(s.weed.per_object && s.weed.weed_box))
    }

    /// The distance between two pieces for the chosen one `gap_mm`.
    fn gap(&self, gap_mm: f64, designs: &[Document]) -> f64 {
        let weed = (blade_steps(&designs[0]).into_iter())
            .filter(|step| step.weed.weed_box && step.weed.per_object)
            // Nearer ones become one box.
            .map(|step| 2.0 * step.weed.margin_mm + MERGE_GAP_MM + APART_MM);
        let looks_around = |o: &Object| {
            o.bridge.is_some()
                || matches!(o.cut.mode, CutMode::MergedOutline | CutMode::VisibleOutline)
        };
        let apart = (designs.iter().flat_map(|d| &d.objects))
            .any(looks_around)
            .then_some(APART_MM);
        weed.chain(apart).fold(gap_mm, f64::max)
    }

    /// `design` as it lies, and turned when `turning` and it can be, for a
    /// sheet with the room `area`.
    fn piece(
        &self,
        design: Document,
        facts: &MirrorFacts,
        turning: bool,
        area: Rect,
    ) -> Result<Piece, CommandError> {
        let size = cut_box(&design, self.knife).map_or((0.0, 0.0), |b| (b.width(), b.height()));
        let measured = |doc: &Document| {
            let flip = cut_flip(doc, facts, self.knife);
            let rooms = rooms(doc, flip.as_ref(), self.knife);
            let room = rooms.values().copied().reduce(|a, b| a.union(b));
            let may = may_turn(doc, &rooms, flip.as_ref(), facts);
            (room.unwrap_or(Rect::ZERO), may)
        };
        let laid = |doc: &Document, room| {
            let units = doc
                .tree()
                .units(&doc.objects.iter().map(|o| o.id).collect::<Vec<_>>());
            Laid {
                clip: Clipboard::take(doc, 0, &units, self.knife),
                room,
            }
        };
        let fits = |(w, h): (f64, f64)| {
            w <= area.width() + FRAME_FIT_MM && h <= area.height() + FRAME_FIT_MM
        };
        let (room, may) = measured(&design);
        let lies = laid(&design, room);
        let here = fits((room.width(), room.height()));
        let mut turned = None;
        if may.is_ok() && (turning || !here) {
            let mut doc = design;
            let ids: Vec<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
            let centre = room.center();
            crate::commands::arrange::turn_unit(&mut doc, &ids, centre, AUTO_TURN_DEG, &[])?;
            crate::offset::follow::follow(&mut doc);
            turned = Some(laid(&doc, measured(&doc).0));
        }
        let there = match &turned {
            Some(t) => fits((t.room.width(), t.room.height())),
            None => fits((room.height(), room.width())),
        };
        let no_room = match (here, there, may) {
            (true, ..) => None,
            (_, true, Err(why)) => Some(why),
            (_, true, Ok(())) if turning => None,
            (_, true, Ok(())) => Some(NoRoom::TurningOff),
            _ if fits(size) || fits((size.1, size.0)) => Some(NoRoom::NotCut),
            _ => Some(NoRoom::Size),
        };
        let turned = turned.filter(|_| turning);
        Ok(Piece {
            lies,
            turned,
            size,
            no_room,
        })
    }
}
