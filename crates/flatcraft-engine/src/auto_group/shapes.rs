//! An Auto-arrange group by shape: its units go by their real outlines, as in
//! Arrange once ([`crate::by_shape`]), and the result by boxes stays the
//! measure.
//!
//! A settled group has to stay as it is when it arranges again. So everything
//! that is packed is seen from the corner of the frame, with every unit at its
//! own angle, on a grid of [`GRID_MM`]: where the group lies and how it is
//! turned right now makes no difference to the last bit.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::auto_arrange::{AutoArrange, Fit, GroupSize, WhyBoxes};
use flatcraft_core::document::{Document, Mirror, Object, ObjectId, StepId, Tool, WeedSettings};
use flatcraft_core::nodes::Tree;
use kurbo::{Point, Rect, Vec2};

use super::layout::{self, Member, Place};
use super::pass::{self, GroupArranged, Unit};
use crate::by_shape::{Better, ByShape, Near, Outlines, Saved, Shaped, better_of_both, shapes_of};
use crate::commands::arrange::{tidy_angles, turn_unit, turned_arrange_bounds};
use crate::commands::{arrange_bounds, inside};
use crate::cutgeom::{Knife, Traced, cut_outline};
use crate::earlier::SheetKey;
use crate::earlier::around::{Around, sheets_with_cuts};
use crate::mirror::MirrorFacts;
use crate::placement::{AutoObject, PackItem, auto_units};
use crate::session::{DocState, Session};
use crate::shape_pack::{Obstacle, Outline, Spacing, Work};

/// How much one command may do for a group, however often it tries: well below a
/// second. A new group without a frame gets it twice, once to find the frame
/// ([`Shaping::start_over`]).
pub const GROUP: Work = Work(40_000_000);

/// How much a look at where the units lie may take ([`Input::lies_well`]).
const LOOK: Work = Work(10_000_000);

/// What the boxes and the outline of one object take, and each line of it: as
/// measured beside the looks of the packer when the outline is made. It counts
/// whether the outline is known already or not, so that the same group
/// always gets the same places.
const OBJECT_WORK: u64 = 25_000;
const LINE_WORK: u64 = 500;

/// What is packed lies on this grid, mm.
const GRID_MM: f64 = 1e-6;

/// How much nearer than asked for a piece may already lie to stay, mm: the
/// rounding to the grid, and float noise.
const LIES_WELL_MM: f64 = 1e-5;

/// What each group took of [`GROUP`] in the command that runs.
#[derive(Debug, Clone, Default)]
pub(crate) struct Spent(Arc<Mutex<BTreeMap<ObjectId, u64>>>);

/// What arranging by shape needs beside the design.
#[derive(Debug, Clone, Default)]
pub struct Shaping {
    outlines: Outlines,
    /// How the job is mirrored; `None` when no group arranges by shape.
    facts: Option<MirrorFacts>,
    /// How many groups arrange by shape.
    groups: usize,
    spent: Spent,
    /// Something of the job that the places by shape depend on has changed.
    pub(crate) job_changed: bool,
    /// They are cut from another sheet now, whose earlier cuts are not read yet.
    pub(crate) later: bool,
    /// Something is being moved, step by step: the groups by shape wait for the
    /// end of it.
    pub(crate) wait: bool,
}

/// All that a plan by shape reads of the job.
struct OfTheJob<'a> {
    /// The steps that are cut the other way round, and how.
    flipped: Option<(Mirror, BTreeSet<StepId>)>,
    /// The steps of the groups that are cut from a sheet with earlier cuts: the
    /// sheet and, for a blade, what weeds over it.
    beside_cuts: Vec<(StepId, &'a SheetKey, Option<WeedSettings>)>,
}

impl<'a> OfTheJob<'a> {
    fn of(
        doc: &Document,
        facts: &MirrorFacts,
        sheets: &'a CutSheets,
        own: &BTreeSet<StepId>,
    ) -> Self {
        let steps = facts.mirrored();
        let flips = facts.choice.filter(|m| m.flips() && !steps.is_empty());
        let weeds = |id: StepId| {
            let step = doc.job.step(id)?;
            (step.tool == Tool::Blade && step.weed.any()).then_some(step.weed)
        };
        let sheets = sheets.0.iter().filter(|(id, _)| own.contains(id));
        Self {
            flipped: flips.map(|m| (m, steps)),
            beside_cuts: sheets.map(|(id, key)| (*id, key, weeds(*id))).collect(),
        }
    }
}

/// The sheets with earlier cuts that the steps of a design are cut from.
#[derive(Debug, Default)]
pub(crate) struct CutSheets(BTreeMap<StepId, SheetKey>);

impl CutSheets {
    /// Of the design `st` as it is now; of none without a group by shape.
    pub(crate) fn of(s: &Session, st: &DocState) -> Self {
        match by_shape(&st.document).next() {
            Some(_) => Self(sheets_with_cuts(s, st)),
            None => Self::default(),
        }
    }
}

/// Whether `doc` has a group by shape.
pub(crate) fn has_any(doc: &Document) -> bool {
    by_shape(doc).next().is_some()
}

/// The groups of `doc` that arrange by shape.
fn by_shape(doc: &Document) -> impl Iterator<Item = ObjectId> {
    let own = |g: &&flatcraft_core::nodes::GroupNode| {
        g.auto_arrange.as_ref().is_some_and(AutoArrange::by_shape)
    };
    doc.groups.iter().filter(own).map(|g| g.id)
}

impl Shaping {
    /// For the groups of `doc`, a design of `s`.
    pub fn of(s: &Session, doc: &Document) -> Self {
        let groups = by_shape(doc).count();
        Self {
            outlines: s.outlines.clone(),
            facts: (groups > 0).then(|| MirrorFacts::from_session(doc, s)),
            groups,
            spent: s.shape_spent.clone(),
            job_changed: false,
            later: false,
            wait: false,
        }
    }

    /// [`Shaping::of`] after a command that made the design `st` of `before`,
    /// which was cut from `sheets`. What is cut from another sheet now is planned
    /// again, once the `earlier` cuts there are read: `late` says that it still is
    /// to be planned for the last one.
    pub(crate) fn after(
        s: &Session,
        (before, sheets): (&Document, &CutSheets),
        st: &DocState,
        earlier: &Around,
        late: bool,
    ) -> Self {
        let doc = &st.document;
        let mut own = Self::of(s, doc);
        let Some(facts) = &own.facts else {
            return own;
        };
        let now = CutSheets::of(s, st);
        let (mut flipped, mut moved_on) = (false, late);
        if before.job != doc.job || sheets.0 != now.0 {
            let tree = doc.tree();
            let held = by_shape(doc).flat_map(|g| tree.leaves_of(g));
            let steps = held.filter_map(|id| Some(doc.get(id)?.step)).collect();
            let was = MirrorFacts::from_session(before, s);
            let was = OfTheJob::of(before, &was, sheets, &steps);
            let is = OfTheJob::of(doc, facts, &now, &steps);
            flipped = was.flipped != is.flipped;
            moved_on |= was.beside_cuts != is.beside_cuts;
        }
        // Without the cuts there it would go right onto them.
        own.job_changed = flipped || (moved_on && !earlier.unread);
        own.later = moved_on && earlier.unread;
        own
    }

    /// Gives `g` the whole of [`GROUP`] again: what came before only looked for
    /// its frame.
    pub(super) fn start_over(&self, g: ObjectId) {
        let mut spent = self.spent.0.lock().unwrap_or_else(PoisonError::into_inner);
        spent.remove(&g);
    }

    /// Notes what was done for `g`, and gives what is left of [`GROUP`].
    fn spend(&self, g: ObjectId, work: u64) -> u64 {
        self.outlines.worked(work);
        let mut spent = self.spent.0.lock().unwrap_or_else(PoisonError::into_inner);
        let own = spent.entry(g).or_default();
        *own += work;
        GROUP.0.saturating_sub(*own)
    }

    /// Whether the job cuts something the other way round.
    fn flips(&self) -> bool {
        self.facts.as_ref().is_some_and(|f| {
            f.choice
                .is_some_and(flatcraft_core::document::Mirror::flips)
                && !f.mirrored().is_empty()
        })
    }

    /// How much of `doc` is too near to an earlier cut, or weeds over one.
    pub(super) fn near(&self, doc: &Document, knife: Knife, earlier: &Around) -> Near {
        let facts = self.facts.as_ref();
        facts.map_or_else(Near::default, |facts| {
            Near::of(&earlier.found(doc, facts, (&self.outlines, knife)))
        })
    }
}

/// How a group that asks for shapes was arranged.
#[derive(Debug, Clone, PartialEq)]
pub struct Fitted {
    pub used: Fit,
    /// Set when it is by boxes.
    pub why_boxes: Option<WhyBoxes>,
    /// Nothing moved: the units lay well, and packed again not all would fit.
    pub kept: bool,
    /// How much shorter it is than by boxes, mm, when as many fit.
    pub shorter_mm: f64,
    /// How many more fit than by boxes.
    pub more: usize,
}

impl Fitted {
    pub(super) fn boxes(why: WhyBoxes) -> Self {
        Self {
            used: Fit::Boxes,
            why_boxes: Some(why),
            kept: false,
            shorter_mm: 0.0,
            more: 0,
        }
    }
}

/// The places of a group by shape, and those by boxes.
pub(super) struct Plan {
    pub arranged: GroupArranged,
    pub fitted: Fitted,
    pub by_boxes: GroupArranged,
    /// Set when it was too much work for a whole [`GROUP`], for
    /// [`AutoArrange::too_much`].
    pub too_much: Option<GroupSize>,
    /// Where the frame has to end at least for the same places.
    pub needs: f64,
}

/// `doc` with the units that `turned` names at their own angle, the turn of the
/// group taken back.
pub(super) fn at_own_angle<'a>(
    doc: &'a Document,
    units: &[Unit],
    turned: impl Fn(&Unit) -> f64,
    knife: Knife,
) -> Cow<'a, Document> {
    let mut own = Cow::Borrowed(doc);
    for u in units {
        let deg = turned(u);
        if deg == 0.0 {
            continue;
        }
        let doc = own.to_mut();
        if let Some(c) = pass::turn_centre(doc, &u.objects, knife) {
            let done = turn_unit(doc, &u.objects, c, -deg, &[]);
            debug_assert!(done.is_ok(), "the units come from the document");
            tidy_angles(doc, &u.objects, &[]);
        }
    }
    own
}

fn on_grid(v: f64) -> f64 {
    (v / GRID_MM).round() * GRID_MM
}

/// `p` as seen from `corner`.
fn seen(p: Point, corner: Point) -> Point {
    Point::new(on_grid(p.x - corner.x), on_grid(p.y - corner.y))
}

fn seen_box(b: Rect, corner: Point) -> Rect {
    Rect::from_points(
        seen(b.origin(), corner),
        seen(Point::new(b.x1, b.y1), corner),
    )
}

fn seen_lines(o: &Outline, corner: Point) -> Outline {
    let of_loop = |(points, closed): &(Vec<Point>, bool)| {
        let points = points.iter().map(|p| seen(*p, corner)).collect();
        (points, *closed)
    };
    Outline {
        loops: o.loops.iter().map(of_loop).collect(),
    }
}

/// Everything a packing depends on. The same one gives the same places.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Input {
    /// The size of the frame, its corner at 0,0.
    area: Rect,
    spacing: Spacing,
    /// Each unit from the corner of its own box, in group order.
    items: Vec<Item>,
    /// The obstacles as the packing by boxes gets them.
    boxes: Vec<Rect>,
    /// The same by shape, each with its distance.
    fixed: Vec<(Outline, f64)>,
    /// How much packing it may take.
    work: Work,
}

#[derive(Debug, Clone, PartialEq)]
struct Item {
    bounds: Rect,
    outline: Outline,
    tolerance_mm: f64,
    /// Its boxes after a turn by 90, 180 and 270 degrees.
    turned: [Option<Rect>; 3],
}

impl Item {
    /// Its box after a turn by `deg`, `None` when it may not turn so.
    fn turned_box(&self, deg: f64) -> Option<Rect> {
        match deg {
            0.0 => Some(self.bounds),
            90.0 => self.turned[0],
            180.0 => self.turned[1],
            _ => self.turned[2],
        }
    }

    /// Its outline after a turn by `deg` and then moved by `by`.
    fn placed(&self, deg: f64, by: Vec2) -> Outline {
        let c = self.bounds.center();
        let turn = |p: Point| match (deg, p - c) {
            (0.0, d) => d,
            (90.0, d) => Vec2::new(-d.y, d.x),
            (180.0, d) => -d,
            (_, d) => Vec2::new(d.y, -d.x),
        };
        let of_loop = |(points, closed): &(Vec<Point>, bool)| {
            let points = points.iter().map(|p| c + turn(*p) + by).collect();
            (points, *closed)
        };
        Outline {
            loops: self.outline.loops.iter().map(of_loop).collect(),
        }
    }
}

impl Input {
    /// With only the work that is `left`, at most [`Input::work`].
    fn pack(&self, left: Work) -> Better<usize> {
        let items: Vec<PackItem<usize>> = (self.items.iter().enumerate())
            .map(|(key, i)| PackItem {
                key,
                bounds: i.bounds,
                turned: i.turned[0].map(|b| b.size().to_vec2()),
            })
            .collect();
        let shaped = |i: &Item| Shaped {
            traced: Traced {
                outline: i.outline.clone(),
                tolerance_mm: i.tolerance_mm,
            },
            turned: i.turned,
        };
        let fixed = self.fixed.iter().map(|(outline, distance_mm)| Obstacle {
            outline,
            distance_mm: *distance_mm,
        });
        let by_shape = ByShape {
            shapes: self.items.iter().map(shaped).enumerate().collect(),
            work: left,
            stop: &|| false,
        };
        better_of_both(
            &items,
            (std::slice::from_ref(&self.boxes), &[fixed.collect()]),
            |_| 0,
            self.area,
            self.spacing,
            &by_shape,
        )
    }

    /// Whether the units, turned and moved so, lie in the frame and keep all
    /// their distances. Two that do so by their boxes are fine too. False when
    /// `left` is not enough to tell; what it took goes off that.
    fn lies_well(&self, at: &[(f64, Vec2)], left: &Cell<u64>) -> bool {
        let mut placed: Vec<(Rect, Outline, f64)> = Vec::with_capacity(at.len());
        for (item, (deg, by)) in self.items.iter().zip(at) {
            let Some(b) = item.turned_box(*deg).map(|b| b + *by) else {
                return false;
            };
            if !inside(b, self.area) {
                return false;
            }
            placed.push((b, item.placed(*deg, *by), item.tolerance_mm));
        }
        let gap = self.spacing.mm;
        let apart = |own: &(Rect, Outline, f64), o: &Outline, gap: f64| {
            let mut rest = left.get();
            let gap = (gap - LIES_WELL_MM).max(0.0);
            let apart = own.1.keeps_apart_within(o, gap, &mut rest);
            left.set(rest);
            apart
        };
        let of_units = placed.iter().enumerate().all(|(n, a)| {
            placed[..n].iter().all(|b| {
                !layout::too_close(a.0, b.0, gap - LIES_WELL_MM) || apart(a, &b.1, gap + a.2 + b.2)
            })
        });
        of_units
            && placed.iter().all(|a| {
                let off = 2.0 * self.spacing.tolerance_mm;
                (self.boxes.iter()).all(|b| !layout::too_close(a.0, *b, gap - LIES_WELL_MM))
                    || self.fixed.iter().all(|(o, mm)| apart(a, o, mm + off))
            })
    }
}

/// The `units` that have a box, as members at their own angle, and `doc` with all
/// of them turned so.
pub(super) fn members<'a, 'u>(
    doc: &'a Document,
    units: &'u [Unit],
    a: &AutoArrange,
    knife: Knife,
) -> (Cow<'a, Document>, Vec<(&'u Unit, Member<ObjectId>)>) {
    let own = at_own_angle(doc, units, |u| pass::turn_of(u, a), knife);
    let shown = (units.iter())
        .filter_map(|u| Some((u, pass::member(&own, u, false, knife)?)))
        .collect();
    (own, shown)
}

/// How long the places of a group in `frame` are, from its top, without the row
/// of those that do not fit.
fn length(arranged: &GroupArranged, frame: Rect) -> f64 {
    let row: BTreeSet<ObjectId> = arranged.overflow.iter().copied().collect();
    let inside = arranged.places.iter().filter(|p| !row.contains(&p.key));
    inside.map(|p| p.at.y1).fold(frame.y0, f64::max) - frame.y0
}

/// What the group `g` saves as it lies, against by boxes; `None` when it is by
/// boxes. As much work as arranging it by boxes.
pub fn saved(doc: &Document, g: ObjectId, knife: Knife, earlier: &Around) -> Option<Saved> {
    let a = doc.group_node(g)?.auto_arrange.as_ref()?;
    if !a.by_shape() || a.why_boxes.is_some() {
        return None;
    }
    let tree = doc.tree();
    let units = pass::units(doc, g);
    let (_, shown) = members(doc, &units, a, knife);
    let only: Vec<Member<ObjectId>> = shown.iter().map(|(_, m)| *m).collect();
    let boxes = layout::arrange(a, &only, &in_the_way(doc, &tree, g, a, knife, earlier));
    let waits = |u: &Unit| u.children.iter().any(|c| a.overflow.contains(c));
    let left = shown.iter().filter(|(u, _)| waits(u)).count();
    let more = boxes.overflow.len().saturating_sub(left);
    let by_boxes_mm = length(&boxes, a.frame);
    let lie = shown.iter().filter(|(u, _)| !waits(u));
    let bottom = lie
        .filter_map(|(u, _)| pass::unit_box(doc, &u.objects, knife))
        .map(|b| b.y1)
        .fold(a.frame.y0, f64::max);
    Some(Saved {
        by_boxes_mm,
        shorter_mm: match more {
            0 => by_boxes_mm - (bottom - a.frame.y0),
            _ => 0.0,
        },
        more,
    })
}

/// The boxes that are in the way of `g` in the frame of `a`.
pub(super) fn in_the_way(
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
    a: &AutoArrange,
    knife: Knife,
    earlier: &Around,
) -> Vec<Rect> {
    let mut boxes = pass::obstacles_in(doc, tree, g, knife, Some(pass::zone(a)));
    boxes.extend(earlier.of_group(doc, tree, g));
    boxes
}

/// How large `g` is, without an outline made for it: its units as `shown`, and
/// the `boxes` in its way.
fn size_of(
    doc: &Document,
    tree: &Tree,
    (g, a): (ObjectId, &AutoArrange),
    shown: &[(&Unit, Member<ObjectId>)],
    boxes: &[Rect],
) -> GroupSize {
    let lines_of = |o: &Object| {
        let lines = o.geometry.iter().map(|p| p.path.elements().len());
        lines.sum::<usize>()
    };
    let own: Vec<&Object> = (shown.iter())
        .flat_map(|(u, _)| pass::counted(doc, &u.objects).unwrap_or_default())
        .collect();
    let mut lines = boxes.len() + own.iter().map(|o| lines_of(o)).sum::<usize>();
    if a.around_others {
        let inside = tree.leaves_of(g).into_iter().collect();
        let others = pass::others(doc, &inside, Some(pass::zone(a)));
        lines += others.map(lines_of).sum::<usize>();
    }
    GroupSize {
        objects: own.len(),
        lines,
        sides_mm: (shown.iter())
            .map(|(_, m)| m.size.width + m.size.height)
            .sum(),
        spacing_mm: a.spacing_mm,
        turning: a.allow_turning,
        width_mm: a.frame.width(),
        limit: GROUP.0,
    }
}

/// What the outlines and the boxes of a group of `size` take. Known before they
/// are made.
fn to_make(size: &GroupSize) -> u64 {
    OBJECT_WORK * size.objects as u64 + LINE_WORK * size.lines as u64
}

/// Whether the units of `g` lie well in the frame of `a` where they are now.
#[allow(clippy::too_many_arguments, reason = "as `plan`")]
pub(super) fn lie_well(
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
    units: &[Unit],
    a: &AutoArrange,
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> bool {
    let (own, shown) = members(doc, units, a, knife);
    let boxes = in_the_way(doc, tree, g, a, knife, earlier);
    let to_make = to_make(&size_of(doc, tree, (g, a), &shown, &boxes));
    if to_make >= GROUP.0 {
        return false;
    }
    with.spend(g, to_make);
    let ga = (g, a);
    let input = input(doc, &own, tree, ga, &shown, &boxes, knife, earlier, with);
    let left = Cell::new(LOOK.0);
    let there = as_they_lie(doc, &input, &shown, a, knife, &left);
    with.outlines.worked(LOOK.0 - left.get());
    there.is_some()
}

/// Arranges the units of `g` by shape into the frame of `a`. Nothing changes in
/// `doc`. What was too much work before ([`AutoArrange::too_much`]) goes by boxes
/// at once.
#[allow(
    clippy::too_many_arguments,
    reason = "what a group is arranged with, as the pass has it"
)]
pub(super) fn plan(
    doc: &Document,
    tree: &Tree,
    g: ObjectId,
    units: &[Unit],
    a: &AutoArrange,
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> Plan {
    with.outlines.planned();
    let (own, shown) = members(doc, units, a, knife);
    let boxes = in_the_way(doc, tree, g, a, knife, earlier);
    let only: Vec<Member<ObjectId>> = shown.iter().map(|(_, m)| *m).collect();
    let by_boxes = layout::arrange(a, &only, &boxes);

    let size = size_of(doc, tree, (g, a), &shown, &boxes);
    let known = a.too_much.filter(|was| !size.is_smaller_than(was));
    let to_make = to_make(&size);
    let work = Work(GROUP.0.saturating_sub(to_make));
    let make = || {
        with.spend(g, to_make);
        let mut input = input(
            doc,
            &own,
            tree,
            (g, a),
            &shown,
            &boxes,
            knife,
            earlier,
            with,
        );
        input.work = work;
        input
    };
    let may_make = work.0 > 0;
    let mut packed: Option<Input> = None;
    let mut better = None;
    // Whether it had all the work that a group may take.
    let mut in_full = true;
    if known.is_none() && may_make {
        let input = make();
        better = with.outlines.packed(&input, with.groups, || {
            let left = with.spend(g, 0).min(work.0);
            in_full = left == work.0;
            if left == 0 {
                return None;
            }
            with.outlines.packs();
            let made = input.pack(Work(left));
            with.spend(g, made.work_done.0);
            // With less than it may take, the end of the work would say how
            // often it was tried. And by boxes all of it was for nothing.
            let too_much = made.ran_out && (!in_full || made.fit_used == Fit::Boxes);
            (!too_much).then_some(made)
        });
        packed = Some(input);
    }
    let too_much = match better {
        Some(_) => None,
        None => known.or(in_full.then_some(size)),
    };
    let mut needs = a.frame.y1;

    let mut fitted = Fitted::boxes(WhyBoxes::TooMuchWork);
    let mut arranged = by_boxes.clone();
    if let (Some(better), Some(input)) = (&better, &packed) {
        fitted.why_boxes = better.why_boxes.or(Some(WhyBoxes::NotBetter));
        // The places by boxes are the measure. Those that `better` was compared
        // with are on the grid, where a tie may go another way.
        let (left, boxes_left) = (better.did_not_fit.len(), by_boxes.overflow.len());
        let shorter_mm = length(&by_boxes, a.frame) - better.bottom;
        let is_better = left < boxes_left || left == boxes_left && shorter_mm > GRID_MM;
        if better.fit_used == Fit::Shapes && is_better {
            fitted = Fitted {
                used: Fit::Shapes,
                why_boxes: None,
                kept: false,
                shorter_mm: match left == boxes_left {
                    true => shorter_mm,
                    false => 0.0,
                },
                more: boxes_left - left,
            };
            arranged = placed(input, better, &only, a);
            // The frame is measured on the grid.
            needs = a.frame.y0 + better.needs + GRID_MM;
        }
    }
    // What lies well is never thrown out of the frame.
    let waits = |u: &Unit| u.children.iter().any(|c| a.overflow.contains(c));
    if !arranged.overflow.is_empty()
        && may_make
        && !shown.iter().any(|(u, _)| waits(u))
        && let Some(there) = {
            let left = Cell::new(LOOK.0);
            let input = packed.unwrap_or_else(make);
            let there = as_they_lie(doc, &input, &shown, a, knife, &left);
            with.outlines.worked(LOOK.0 - left.get());
            there
        }
    {
        fitted = Fitted {
            used: Fit::Shapes,
            why_boxes: None,
            kept: true,
            shorter_mm: 0.0,
            more: by_boxes.overflow.len(),
        };
        arranged = there;
    }
    Plan {
        arranged,
        fitted,
        by_boxes,
        too_much,
        needs,
    }
}

/// The places of `better` on the mat, in group order, and the row of those that
/// do not fit.
fn placed(
    input: &Input,
    better: &Better<usize>,
    members: &[Member<ObjectId>],
    a: &AutoArrange,
) -> GroupArranged {
    let corner = a.frame.origin().to_vec2();
    let by_key: BTreeMap<usize, _> = better.places.iter().map(|p| (p.key, p)).collect();
    let mut arranged = pass::nothing();
    let mut left = Vec::new();
    for (n, m) in members.iter().enumerate() {
        let place = by_key.get(&n).and_then(|p| {
            let b = input.items[n].turned_box(p.turn_deg)?;
            Some(Place {
                key: m.key,
                at: b + p.by + corner,
                turn_deg: p.turn_deg,
            })
        });
        match place {
            Some(place) => arranged.places.push(place),
            None => {
                left.push(*m);
                arranged.overflow.push(m.key);
            }
        }
    }
    let row = layout::overflow_row(a.frame, a.spacing_mm, &left);
    arranged.places.extend(row);
    arranged
}

/// The units where they lie now, when all of them lie well in the frame and what
/// is `left` is enough to tell.
fn as_they_lie(
    doc: &Document,
    input: &Input,
    shown: &[(&Unit, Member<ObjectId>)],
    a: &AutoArrange,
    knife: Knife,
    left: &Cell<u64>,
) -> Option<GroupArranged> {
    let mut arranged = pass::nothing();
    let mut at = Vec::with_capacity(shown.len());
    for ((u, m), item) in shown.iter().zip(&input.items) {
        let turn_deg = pass::turn_of(u, a);
        let now = pass::unit_box(doc, &u.objects, knife)?;
        let own = item.turned_box(turn_deg)?;
        at.push((
            turn_deg,
            seen(now.origin(), a.frame.origin()) - own.origin(),
        ));
        arranged.places.push(Place {
            key: m.key,
            at: now,
            turn_deg,
        });
    }
    input.lies_well(&at, left).then_some(arranged)
}

/// What is packed. `own` is `doc` with every unit at its own angle.
#[allow(clippy::too_many_arguments, reason = "as `plan`")]
fn input(
    doc: &Document,
    own: &Document,
    tree: &Tree,
    (g, a): (ObjectId, &AutoArrange),
    shown: &[(&Unit, Member<ObjectId>)],
    boxes: &[Rect],
    knife: Knife,
    earlier: &Around,
    with: &Shaping,
) -> Input {
    let mut leaves = Vec::new();
    for (u, m) in shown {
        let may_turn = a.allow_turning && m.turned_size.is_some();
        for o in pass::counted(own, &u.objects).unwrap_or_default() {
            let turned = may_turn.then(|| turned_arrange_bounds(o, knife));
            let leaf = AutoObject {
                key: o.id,
                visible: true,
                bounds: arrange_bounds(o, knife),
                may_turn,
                turned_bounds: turned.flatten(),
                frame: None,
            };
            leaves.push((u.key, leaf));
        }
    }
    let objects = auto_units(&leaves);
    // The group flips as one, which changes no distance in it.
    let turning = a.allow_turning;
    let sources = (&with.outlines, knife);
    let mut shapes = shapes_of(own, &leaves, &objects, turning, None, sources);
    let mut items = Vec::with_capacity(shown.len());
    for (u, m) in shown {
        let bounds = objects.iter().find(|o| o.key == u.key);
        // A member has a box, so this is only for safety.
        let bounds = bounds
            .and_then(|o| o.bounds)
            .unwrap_or(Rect::from_origin_size(Point::ORIGIN, m.size));
        let shape = shapes.remove(&u.key).unwrap_or_else(|| Shaped {
            traced: Traced::of_box(bounds),
            turned: [None; 3],
        });
        let corner = bounds.origin();
        items.push(Item {
            bounds: seen_box(bounds, corner),
            outline: seen_lines(&shape.traced.outline, corner),
            tolerance_mm: shape.traced.tolerance_mm + GRID_MM,
            turned: shape.turned.map(|b| Some(seen_box(b?, corner))),
        });
    }
    let corner = a.frame.origin();
    let near = |b: Rect, mm: f64| pass::touches(b, a.frame.inflate(mm, mm));
    let mut fixed = Vec::new();
    let mut off = items.iter().map(|i| i.tolerance_mm).fold(GRID_MM, f64::max);
    if with.flips() {
        // What lies outside is cut the other way round, and not as the group
        // is: only the boxes say where.
        let box_of = |b: &Rect| (Traced::of_box(seen_box(*b, corner)).outline, a.spacing_mm);
        fixed.extend(boxes.iter().map(box_of));
    } else {
        for t in staying(doc, tree, (g, a), knife, &with.outlines) {
            off = off.max(t.tolerance_mm + GRID_MM);
            fixed.push((seen_lines(&t.outline, corner), a.spacing_mm));
        }
        for t in earlier.traced_for(doc, &tree.leaves_of(g)) {
            // The packer adds only the error of the pieces.
            let mm = earlier.room_mm() + t.tolerance_mm;
            if t.outline.bounds().is_some_and(|b| near(b, mm + 1.0)) {
                fixed.push((seen_lines(&t.outline, corner), mm));
            }
        }
    }
    Input {
        area: Rect::new(
            0.0,
            0.0,
            on_grid(a.frame.width()),
            on_grid(a.frame.height()),
        ),
        spacing: Spacing {
            mm: a.spacing_mm,
            tolerance_mm: off,
        },
        items,
        boxes: boxes.iter().map(|b| seen_box(*b, corner)).collect(),
        fixed,
        work: GROUP,
    }
}

/// The outlines of the objects outside of `g` that are in the way of it, and of
/// the bridges that join them: what those hold is cut as one piece.
fn staying(
    doc: &Document,
    tree: &Tree,
    (g, a): (ObjectId, &AutoArrange),
    knife: Knife,
    outlines: &Outlines,
) -> Vec<Traced> {
    if !a.around_others {
        return Vec::new();
    }
    let inside = tree.leaves_of(g).into_iter().collect();
    let others: Vec<&Object> = pass::others(doc, &inside, Some(pass::zone(a))).collect();
    let mut all: Vec<Traced> = others
        .iter()
        .filter_map(|o| outlines.of(o, knife))
        .collect();
    for o in doc.objects.iter().filter(|o| o.visible) {
        let hosts = o.bridge.as_ref().map_or(&[][..], |b| &b.hosts);
        // Its box does not count, so it takes no room beside its objects.
        let held = hosts
            .iter()
            .filter_map(|h| others.iter().find(|o| o.id == *h))
            .filter_map(|o| arrange_bounds(o, knife))
            .reduce(|a, b| a.union(b));
        if let (Some(b), Some(band)) = (held, cut_outline(o, knife)) {
            all.push(band.moved(|p| Point::new(p.x.clamp(b.x0, b.x1), p.y.clamp(b.y0, b.y1))));
        }
    }
    all
}
