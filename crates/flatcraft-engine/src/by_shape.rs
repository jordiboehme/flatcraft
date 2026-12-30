//! Packing by the real shapes, and the choice between that and the boxes.
//!
//! By boxes is what FlatCraft always did, and it stays the measure: a packing
//! by shape counts only when it leaves fewer pieces over or is shorter
//! ([`better_of_both`]). Every sheet and every frame decides that in this one
//! place.
//!
//! The outlines come from the geometry that the boxes are measured with
//! ([`crate::cutgeom::cut_outline`]), without what lies inside of them
//! ([`crate::shape_pack::Outline::simple`]).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use flatcraft_core::auto_arrange::Fit;
pub use flatcraft_core::auto_arrange::WhyBoxes;
use flatcraft_core::document::{Document, Mirror, Object, ObjectId};
use flatcraft_core::geometry::CutPath;
use kurbo::{Point, Rect, Vec2};

use crate::auto_group::shapes::Input as GroupInput;
use crate::commands::{arrange_bounds, centred_arrange_bounds_turned, inside, placed_frame};
use crate::cutgeom::{BoundsMemoKey, Knife, Traced, cut_outline};
use crate::earlier::around::Known;
use crate::mirror::CutFlip;
use crate::placement::{
    AUTO_TURN_DEG, AutoObject, EarlierCuts, PackItem, Packing, auto_turn, pack_on_sheets, repivot,
    snapped,
};
use crate::recent::Recent;
use crate::shape_pack::{Obstacle, Quarter, ShapeItem, Spacing, Work, pack_shapes};

/// How much Arrange once may do ([`Work`]): some seconds at most.
pub const ONCE: Work = Work(200_000_000);

/// Where one piece goes: it turns by `turn_deg` clockwise about the centre of
/// its box, then it moves by `by`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place<K> {
    pub key: K,
    pub turn_deg: f64,
    pub by: Vec2,
}

/// How much of a design is too near to earlier cuts.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Near {
    objects: usize,
    /// Steps whose weeding lines may run over one.
    weeding: usize,
}

impl Near {
    pub(crate) fn of(found: &crate::earlier::around::Found) -> Self {
        Self {
            objects: found.too_near.len(),
            weeding: found.weeding.len(),
        }
    }

    pub(crate) fn any(self) -> bool {
        self != Self::default()
    }

    /// Why by shape is not taken when it lies like this and by boxes like
    /// `boxes`; `None` when it is no worse.
    pub(crate) fn worse_than(self, boxes: Self) -> Option<WhyBoxes> {
        (self.objects + self.weeding > boxes.objects + boxes.weeding).then_some(
            match self.objects > boxes.objects {
                true => WhyBoxes::NearEarlierCuts,
                false => WhyBoxes::WeedingNearEarlierCuts,
            },
        )
    }
}

/// What a packing by shape saves against the one by boxes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Saved {
    /// How long it is by boxes, from the top of the area, mm.
    pub by_boxes_mm: f64,
    pub shorter_mm: f64,
    /// How many more there is room for.
    pub more: usize,
}

impl Saved {
    /// How much shorter it is, in whole percent.
    pub fn percent(&self) -> u32 {
        match self.by_boxes_mm > 0.0 {
            true => (100.0 * self.shorter_mm / self.by_boxes_mm)
                .round()
                .max(0.0) as u32,
            false => 0,
        }
    }
}

/// The better packing of the two.
#[derive(Debug, Clone, PartialEq)]
pub struct Better<K> {
    pub places: Vec<Place<K>>,
    pub did_not_fit: Vec<K>,
    /// The extent of the exact boxes of the placed pieces, as in [`Packing`].
    pub bottom: f64,
    pub right: f64,
    /// Where the area has to end at least for the same places
    /// ([`crate::shape_pack::ShapePacking::needs`]).
    pub needs: f64,
    pub fit_used: Fit,
    /// Set when shapes were asked for and boxes are the result.
    pub why_boxes: Option<WhyBoxes>,
    /// How much shorter it is than by boxes, mm, when as many are placed.
    pub shorter_mm: f64,
    /// How many more are placed than by boxes.
    pub more: usize,
    /// What the packing by shape took.
    pub work_done: Work,
    /// The work ended before it was done.
    pub ran_out: bool,
}

/// A piece as By shape needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Shaped {
    pub traced: Traced,
    /// Its exact boxes after a turn by 90, 180 and 270 degrees about the
    /// centre of its box; `None` for a turn it may not take.
    pub turned: [Option<Rect>; 3],
}

/// What [`better_of_both`] needs beside the boxes.
pub struct ByShape<'a, K> {
    /// The pieces and the objects that stay, by their keys.
    pub shapes: BTreeMap<K, Shaped>,
    pub work: Work,
    /// Asked now and then: true ends it.
    pub stop: &'a dyn Fn() -> bool,
}

/// The places of a packing by boxes; `turned_box` is the exact box of a piece
/// after a turn by [`AUTO_TURN_DEG`].
pub(crate) fn by_boxes<K: Copy + Ord>(
    items: &[PackItem<K>],
    packing: Packing<K>,
    turned_box: impl Fn(&K) -> Option<Rect>,
) -> Better<K> {
    let place = |p: &crate::placement::Placed<K>| {
        let b = items.iter().find(|i| i.key == p.key)?.bounds;
        Some(match turned_box(&p.key).filter(|_| p.turned) {
            // The move takes the true turned box's top-left to the spot.
            Some(tb) => Place {
                key: p.key,
                turn_deg: AUTO_TURN_DEG,
                by: (b.origin() + p.delta) - tb.origin(),
            },
            None => Place {
                key: p.key,
                turn_deg: 0.0,
                by: p.delta,
            },
        })
    };
    Better {
        places: packing.placed.iter().filter_map(place).collect(),
        did_not_fit: packing.did_not_fit,
        bottom: packing.bottom,
        right: packing.right,
        needs: packing.bottom,
        fit_used: Fit::Boxes,
        why_boxes: None,
        shorter_mm: 0.0,
        more: 0,
        work_done: Work(0),
        ran_out: false,
    }
}

/// What the pieces of Arrange once keep clear of: the boxes as the packing by
/// boxes gets them, the objects that stay and the earlier cuts.
type InTheWay<'a, K> = (&'a [Vec<Rect>], &'a [(K, Rect)], &'a EarlierCuts<K>);

/// [`better_of_both`] of the `items` of Arrange once, which keep clear of the
/// objects `stay` and of the cuts of `earlier`. `boxes` are both as the packing
/// by boxes gets them, a list for each of [`EarlierCuts::sheets`] and one for
/// all of them. By shape each keeps its own distance.
pub(crate) fn better_on_sheets<K: Copy + Ord>(
    items: &[PackItem<K>],
    (boxes, stay, earlier): InTheWay<K>,
    of: impl Fn(&K) -> usize,
    (area, spacing): (Rect, f64),
    by_shape: &ByShape<K>,
) -> Better<K> {
    // What nobody traced counts by its box.
    let traced = |(key, b): &(K, Rect)| match by_shape.shapes.get(key) {
        Some(own) => Arc::new(own.traced.clone()),
        None => Arc::new(Traced::of_box(*b)),
    };
    let stay: Vec<Arc<Traced>> = stay.iter().map(traced).collect();
    let sheets: Vec<Vec<Arc<Traced>>> = (earlier.sheets.iter().enumerate())
        .map(|(n, boxes)| match earlier.pieces.get(n) {
            Some(pieces) if !pieces.is_empty() => pieces.clone(),
            _ => (boxes.iter().map(|b| Arc::new(Traced::of_box(*b)))).collect(),
        })
        .collect();
    let of_item = |i: &PackItem<K>| by_shape.shapes.get(&i.key).map(|own| &own.traced);
    let own = items.iter().filter_map(of_item);
    let off = own.chain(stay.iter().map(|t| &**t)).map(|t| t.tolerance_mm);
    let spacing = Spacing {
        mm: spacing,
        tolerance_mm: off.fold(0.0, f64::max),
    };
    let fixed: Vec<Vec<Obstacle>> = (0..boxes.len())
        .map(|n| {
            let cuts: Vec<&Arc<Traced>> = match sheets.get(n) {
                Some(own) => own.iter().collect(),
                None => sheets.iter().flatten().collect(),
            };
            let stay = stay.iter().map(|t| Obstacle {
                outline: &t.outline,
                distance_mm: spacing.mm,
            });
            // The packer adds only the error of the pieces.
            let cuts = cuts.into_iter().map(|t| Obstacle {
                outline: &t.outline,
                distance_mm: earlier.distance + t.tolerance_mm,
            });
            stay.chain(cuts).collect()
        })
        .collect();
    better_of_both(items, (boxes, &fixed), of, area, spacing, by_shape)
}

/// Packs by boxes and by shape, and gives the better one: with fewer pieces
/// left over, then shorter by the exact boxes. When both are the same it is
/// the one by boxes, to the last bit what it is without shapes.
///
/// `items`, `boxes`, `of`, `area` and `spacing` are what the packing by boxes
/// gets, with the `boxes` as obstacles. `fixed` are the same obstacles by
/// shape, list by list. A piece that `by_shape` does not know packs by its
/// box.
pub(crate) fn better_of_both<K: Copy + Ord, O: AsRef<[Rect]>>(
    items: &[PackItem<K>],
    (boxes, fixed): (&[O], &[Vec<Obstacle>]),
    of: impl Fn(&K) -> usize,
    area: Rect,
    spacing: Spacing,
    by_shape: &ByShape<K>,
) -> Better<K> {
    let packing = pack_on_sheets(items, boxes, &of, area, spacing.mm);
    let turned = |key: &K, turn: usize| by_shape.shapes.get(key)?.turned[turn];
    let mut best = by_boxes(items, packing, |key| turned(key, 0));
    let outline_of = |i: &PackItem<K>| match by_shape.shapes.get(&i.key) {
        Some(own) => own.traced.outline.clone(),
        None => Traced::of_box(i.bounds).outline,
    };
    let outlines: Vec<_> = items.iter().map(outline_of).collect();
    let turns: Vec<Vec<Quarter>> = items
        .iter()
        .map(|i| {
            let allowed = Quarter::ALL.into_iter().enumerate();
            let allowed = allowed.filter(|(n, _)| *n == 0 || turned(&i.key, n - 1).is_some());
            allowed.map(|(_, turn)| turn).collect()
        })
        .collect();
    let shapes: Vec<ShapeItem<K>> = items
        .iter()
        .enumerate()
        .map(|(n, i)| ShapeItem {
            key: i.key,
            outline: &outlines[n],
            bounds: around_all(i.bounds, by_shape.shapes.get(&i.key)),
            turns: &turns[n],
        })
        .collect();
    let packed = pack_shapes(
        &shapes,
        fixed,
        of,
        area,
        spacing,
        by_shape.work,
        by_shape.stop,
    );
    let Some(packed) = packed else {
        best.why_boxes = Some(WhyBoxes::Stopped);
        return best;
    };
    best.work_done = packed.work_done;
    best.ran_out = packed.ran_out;
    if packed.passes == 0 {
        best.why_boxes = Some(WhyBoxes::TooMuchWork);
        return best;
    }
    best.why_boxes = Some(WhyBoxes::NotBetter);
    let (mut bottom, mut right) = (area.y0, area.x0);
    let mut places = Vec::with_capacity(packed.placed.len());
    for p in &packed.placed {
        let Some(own) = items.iter().find(|i| i.key == p.key) else {
            return best;
        };
        let b = match p.turn {
            Quarter::Deg0 => Some(own.bounds),
            Quarter::Deg90 => turned(&p.key, 0),
            Quarter::Deg180 => turned(&p.key, 1),
            Quarter::Deg270 => turned(&p.key, 2),
        };
        let Some(b) = b.map(|b| b + p.delta).filter(|b| inside(*b, area)) else {
            return best;
        };
        (bottom, right) = (bottom.max(b.y1), right.max(b.x1));
        places.push(Place {
            key: p.key,
            turn_deg: p.turn.degrees(),
            by: p.delta,
        });
    }
    let (left, was) = (packed.did_not_fit.len(), best.did_not_fit.len());
    if (left, snapped(bottom)) >= (was, snapped(best.bottom)) {
        return best;
    }
    Better {
        places,
        did_not_fit: packed.did_not_fit,
        shorter_mm: if left == was {
            best.bottom - bottom
        } else {
            0.0
        },
        more: was - left,
        bottom,
        right,
        needs: packed.needs.max(bottom),
        fit_used: Fit::Shapes,
        why_boxes: None,
        work_done: packed.work_done,
        ran_out: packed.ran_out,
    }
}

/// `b` as large as it has to be to hold every exact turned box of `own`, turned
/// back: strokes and slivers are worked out anew at every turn. The centre
/// stays.
fn around_all(b: Rect, own: Option<&Shaped>) -> Rect {
    let turned = own.map_or(&[][..], |own| &own.turned);
    let more = turned.iter().enumerate().filter_map(|(n, t)| {
        let size = match n {
            1 => b.size().to_vec2(),
            _ => Vec2::new(b.height(), b.width()),
        };
        let (t, swapped) = ((*t)?, Rect::from_center_size(b.center(), size.to_size()));
        let x = (swapped.x0 - t.x0).max(t.x1 - swapped.x1);
        Some(x.max((swapped.y0 - t.y0).max(t.y1 - swapped.y1)))
    });
    let more = more.fold(0.0, f64::max);
    match snapped(more) > 0 {
        true => b.inflate(more, more),
        false => b,
    }
}

// ------------------------------------------------------------- the outlines

/// How many outlines are kept, and how many points in all of them. More than a
/// large design has objects: every command looks at them all.
const MOST_KEPT: usize = 8192;
const MOST_POINTS: usize = 2_000_000;

/// How many places are kept for which it is known whether an object is too near
/// to an earlier cut there.
const MOST_SPOTS: usize = 2 * MOST_KEPT;

/// How many packings are kept for each group by shape: a command arranges its
/// group, the pass after it arranges the group again, and undo goes back.
const PACKED_EACH: usize = 4;

/// How many packings of groups are kept, at least and at most.
const PACKED: std::ops::RangeInclusive<usize> = 8..=64;

/// The outlines of shapes, made once and kept while the shape stays as it is.
/// They belong to a session and never go into a project. A changed shape,
/// scale, turn, mirror or cut option has another key. An outline keeps no shape
/// of a closed project, only its place in the memory, so that no other shape
/// gets the same key. Clones share what is kept.
#[derive(Debug, Clone, Default)]
pub struct Outlines(Arc<Mutex<Kept>>);

/// What the groups by shape of a session took so far, counted and not timed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Took {
    /// How often a group was planned by shape.
    pub plans: usize,
    /// How often one was really packed by shape.
    pub packs: usize,
    /// All of its [`Work`].
    pub work: u64,
}

/// What the checks against the earlier cuts of a session looked at so far,
/// counted and not timed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Looked {
    /// How many outlines were made, for packing by shape too.
    pub outlines: usize,
    /// How many were held against the pieces that are cut already.
    pub compared: usize,
    /// How often that was known from before.
    pub known: usize,
    /// What is kept now: outlines, answers against earlier cuts, and packings.
    pub kept: [usize; 3],
}

#[derive(Debug)]
struct Kept {
    took: Took,
    looked: Looked,
    traced: Recent<BoundsMemoKey, (Weak<Vec<CutPath>>, Drawn)>,
    near: Recent<Spot, Verdict>,
    /// The last packings of groups, the last one used at the end.
    packed: VecDeque<(GroupInput, Better<usize>)>,
    /// How many of them are kept.
    most_packed: usize,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            took: Took::default(),
            looked: Looked::default(),
            traced: Recent::new(MOST_KEPT, MOST_POINTS),
            near: Recent::new(MOST_SPOTS, usize::MAX),
            packed: VecDeque::new(),
            most_packed: 0,
        }
    }
}

impl Outlines {
    /// The outline of `o` where it lies: of what [`arrange_bounds`] is the box
    /// of. `None` without one.
    pub fn of(&self, o: &Object, knife: Knife) -> Option<Traced> {
        let bounds = arrange_bounds(o, knife)?;
        let own = match o.geometry.is_empty() {
            true => Traced::of_box(placed_frame(o)?),
            false => {
                let by = o.transform.center_mm.to_vec2();
                self.at_origin(o, knife).traced.moved(|p| p + by)
            }
        };
        // Lines without a length have a box and no outline.
        let known = own.outline.bounds().is_some();
        Some(if known { own } else { Traced::of_box(bounds) })
    }

    /// What `pack` makes of `input`, or what it made of it before, for a design
    /// with so many `groups` by shape. `None` when it was too much work.
    pub(crate) fn packed(
        &self,
        input: &GroupInput,
        groups: usize,
        pack: impl FnOnce() -> Option<Better<usize>>,
    ) -> Option<Better<usize>> {
        {
            let packed = &mut self.kept().packed;
            if let Some(n) = packed.iter().position(|(i, _)| i == input) {
                let known = packed.remove(n)?;
                let made = known.1.clone();
                packed.push_back(known);
                return Some(made);
            }
        }
        let made = pack()?;
        let kept = &mut *self.kept();
        let most = (PACKED_EACH * groups).clamp(*PACKED.start(), *PACKED.end());
        kept.most_packed = kept.most_packed.max(most);
        if kept.packed.len() >= kept.most_packed {
            kept.packed.pop_front();
        }
        kept.packed.push_back((input.clone(), made.clone()));
        Some(made)
    }

    /// See [`Took`].
    pub(crate) fn took(&self) -> Took {
        self.kept().took
    }

    /// See [`Looked`].
    #[cfg(feature = "build-counters")]
    pub(crate) fn looked(&self) -> Looked {
        let kept = self.kept();
        Looked {
            kept: [kept.traced.len(), kept.near.len(), kept.packed.len()],
            ..kept.looked
        }
    }

    /// Notes that a group is planned by shape.
    pub(crate) fn planned(&self) {
        self.kept().took.plans += 1;
    }

    /// Notes `work` for a group by shape.
    pub(crate) fn worked(&self, work: u64) {
        self.kept().took.work += work;
    }

    /// Notes that one is really packed.
    pub(crate) fn packs(&self) {
        self.kept().took.packs += 1;
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Lets go of what a project that was closed leaves behind. A packing does
    /// not say whose it is: they go when no group of the projects `open` is by
    /// shape. Else the next ones push them out.
    pub(crate) fn forget_closed<'a>(&self, mut open: impl Iterator<Item = &'a Document>) {
        let kept = &mut *self.kept();
        kept.traced.keep(is_there);
        kept.near.keep(is_asked);
        if !open.any(crate::auto_group::shapes::has_any) {
            kept.packed.clear();
        }
    }

    /// The lines that `o` is cut along where it lies; `None` when nothing is, and
    /// only its box is known. They are the same wherever it lies.
    fn lines(&self, o: &Object, knife: Knife) -> Option<Traced> {
        let by = o.transform.center_mm.to_vec2();
        let Drawn { traced, is_cut } = self.at_origin(o, knife);
        is_cut.then(|| traced.moved(|p| p + by))
    }

    /// Whether `look` finds the lines of `o`, flipped across `flip`, too near to
    /// the pieces of `sheet` for `distance_mm`. It is asked once for each place.
    pub(crate) fn is_near(
        &self,
        (o, knife): (&Object, Knife),
        flip: Option<f64>,
        (sheet, distance_mm): (&Arc<Known>, f64),
        look: impl FnOnce(&Traced) -> bool,
    ) -> bool {
        let center = o.transform.center_mm;
        let spot = Spot {
            shape: BoundsMemoKey::of(o, knife),
            at: [center.x, center.y].map(f64::to_bits),
            flip: flip.map(f64::to_bits),
            sheet: Arc::as_ptr(sheet) as usize,
            distance: distance_mm.to_bits(),
        };
        {
            let kept = &mut *self.kept();
            if let Some((.., near)) = kept.near.get(&spot) {
                kept.looked.known += 1;
                return *near;
            }
        }
        let near = self.lines(o, knife).is_none_or(|own| {
            let own = match flip {
                Some(x) => own.moved(|p| Point::new(2.0 * x - p.x, p.y)),
                None => own,
            };
            self.kept().looked.compared += 1;
            look(&own)
        });
        let entry = (Arc::downgrade(&o.geometry), Arc::downgrade(sheet), near);
        self.kept().near.put(spot, entry, 0, is_asked);
        near
    }

    fn at_origin(&self, o: &Object, knife: Knife) -> Drawn {
        let key = BoundsMemoKey::of(o, knife);
        if let Some((_, drawn)) = self.kept().traced.get(&key) {
            return drawn.clone();
        }
        #[cfg(test)]
        tests::TRACED.with(|n| n.set(n.get() + 1));
        let mut centred = crate::line_styles::shape_of(o);
        centred.transform.center_mm = Point::ORIGIN;
        let cut = cut_outline(&centred, knife);
        let is_cut = cut.is_some();
        let traced = cut.unwrap_or_else(|| Traced::of_lines(&centred.placed_paths()));
        let traced = Arc::new(traced.simple());
        let points: usize = traced.outline.loops.iter().map(|l| l.0.len()).sum();
        let drawn = Drawn { traced, is_cut };
        let mut kept = self.kept();
        kept.looked.outlines += 1;
        let entry = (Arc::downgrade(&o.geometry), drawn.clone());
        kept.traced.put(key, entry, points, is_there);
        drawn
    }
}

/// An outline about the centre of its object.
#[derive(Debug, Clone)]
struct Drawn {
    traced: Arc<Traced>,
    /// Something of it is cut. Else it is of the lines as they are.
    is_cut: bool,
}

/// Where the lines of an object are held against the pieces of a sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Spot {
    shape: BoundsMemoKey,
    at: [u64; 2],
    flip: Option<u64>,
    sheet: usize,
    distance: u64,
}

/// Whether they are too near there. It keeps neither the shape nor the sheet,
/// only their places in the memory, as the outlines do.
type Verdict = (Weak<Vec<CutPath>>, Weak<Known>, bool);

/// Whether anybody can ask for the outline again.
fn is_there((shape, _): &(Weak<Vec<CutPath>>, Drawn)) -> bool {
    shape.strong_count() > 0
}

/// Whether anybody can ask for the verdict again.
fn is_asked((shape, sheet, _): &Verdict) -> bool {
    shape.strong_count() > 0 && sheet.strong_count() > 0
}

/// The shapes of the items `units` of Arrange once, which hold the `leaves` as
/// [`crate::placement::auto_units`] has them. With `turning` each that may
/// turn also gets its turned boxes. `flip` is how the job is mirrored: what
/// flips on the spot keeps the room on both sides.
pub(crate) fn shapes_of(
    doc: &Document,
    leaves: &[(ObjectId, AutoObject<ObjectId>)],
    units: &[AutoObject<ObjectId>],
    turning: bool,
    flip: Option<&CutFlip>,
    (outlines, knife): (&Outlines, Knife),
) -> BTreeMap<ObjectId, Shaped> {
    let mut members: BTreeMap<ObjectId, Vec<&AutoObject<ObjectId>>> = BTreeMap::new();
    for (unit, leaf) in leaves {
        members.entry(*unit).or_default().push(leaf);
    }
    let bridges: Vec<&Object> = (doc.objects.iter())
        .filter(|o| o.visible && o.bridge.is_some())
        .collect();
    let mut all = BTreeMap::new();
    for unit in units {
        let (Some(own), Some(bounds)) = (members.get(&unit.key), unit.bounds) else {
            continue;
        };
        let counted: Vec<&AutoObject<ObjectId>> = (own.iter().copied())
            .filter(|o| o.visible || !unit.visible)
            .collect();
        let turn = turning && unit.may_turn;
        let traced = traced(doc, &counted, bounds, &bridges, (outlines, knife));
        let traced = match flip {
            Some(flip) => on_both_sides(traced, &counted, bounds, flip, turn),
            None => traced,
        };
        let boxes = |deg: f64| -> Option<Rect> {
            let of_leaf = |o: &&AutoObject<ObjectId>| {
                let (b, o) = (o.bounds?, doc.get(o.key)?);
                let centre = auto_turn(b.center(), &[o.transform.center_mm], deg)[0];
                let turned = centred_arrange_bounds_turned(o, knife, deg)? + centre.to_vec2();
                Some(repivot(turned, b.center(), bounds.center(), deg))
            };
            let boxes: Option<Vec<Rect>> = counted.iter().map(of_leaf).collect();
            boxes?.into_iter().reduce(|a, b| a.union(b))
        };
        let turned = match turn {
            // As the packing by boxes has it.
            true => [unit.turned_bounds, boxes(180.0), boxes(270.0)],
            false => [None; 3],
        };
        all.insert(unit.key, Shaped { traced, turned });
    }
    all
}

/// The outline of an item with the objects `counted` and the box `bounds`.
fn traced(
    doc: &Document,
    counted: &[&AutoObject<ObjectId>],
    bounds: Rect,
    bridges: &[&Object],
    (outlines, knife): (&Outlines, Knife),
) -> Traced {
    let mut own = Traced::default();
    let mut parts = 0;
    let mut frames: BTreeSet<ObjectId> = BTreeSet::new();
    for leaf in counted {
        let part = match leaf.frame {
            Some((group, _)) if !frames.insert(group) => continue,
            Some((_, frame)) => Some(Traced::of_box(frame)),
            None => doc.get(leaf.key).and_then(|o| outlines.of(o, knife)),
        };
        // Its box is known, so this is never needed; the room is taken then.
        own.join(part.unwrap_or_else(|| Traced::of_box(bounds)));
        parts += 1;
    }
    // What a bridge joins is cut as one piece. The box does not count it.
    let within = |id: &ObjectId| counted.iter().any(|o| o.key == *id);
    for o in bridges {
        let hosts = o.bridge.as_ref().map_or(&[][..], |b| &b.hosts);
        if hosts.is_empty() || !hosts.iter().all(within) {
            continue;
        }
        if let Some(band) = cut_outline(o, knife) {
            let clamp = |p: Point| {
                Point::new(
                    p.x.clamp(bounds.x0, bounds.x1),
                    p.y.clamp(bounds.y0, bounds.y1),
                )
            };
            own.join(band.moved(clamp));
            parts += 1;
        }
    }
    if parts > 1 { own.simple() } else { own }
}

/// How far the line an item flips across may be off the middle of its box, mm.
const MIDDLE_MM: f64 = 0.01;

/// `traced` for an item that `flip` cuts the other way round: as it lies and as
/// it is cut. One that does not flip about the middle of its box is cut
/// elsewhere, and counts by its box as it does By boxes.
fn on_both_sides(
    traced: Traced,
    counted: &[&AutoObject<ObjectId>],
    bounds: Rect,
    flip: &CutFlip,
    turning: bool,
) -> Traced {
    if flip.mirror != Mirror::EachGroup {
        return traced;
    }
    let axes: Vec<f64> = (counted.iter())
        .filter_map(|o| flip.axes.get(&o.key).copied())
        .collect();
    if axes.is_empty() {
        return traced;
    }
    let c = bounds.center();
    if axes.iter().any(|x| (x - c.x).abs() > MIDDLE_MM) {
        return Traced::of_box(bounds);
    }
    let mut both = traced.clone();
    both.join(traced.moved(|p| Point::new(2.0 * c.x - p.x, p.y)));
    if turning {
        // Turned by a quarter it flips across its other middle.
        both.join(traced.moved(|p| Point::new(p.x, 2.0 * c.y - p.y)));
    }
    both.tolerance_mm += 2.0 * MIDDLE_MM;
    both
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How many outlines this thread made.
        pub(super) static TRACED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    const AREA: Rect = Rect::new(0.0, 0.0, 100.0, 300.0);

    fn drawn(d: &str) -> CutPath {
        CutPath {
            path: kurbo::BezPath::from_svg(d).unwrap(),
            color: None,
            label: None,
            paint: Default::default(),
        }
    }

    fn never() -> bool {
        false
    }

    /// A "C" of 80 x 60, open to the right.
    fn cee() -> Traced {
        let points = [
            (0.0, 0.0),
            (80.0, 0.0),
            (80.0, 8.0),
            (8.0, 8.0),
            (8.0, 52.0),
            (80.0, 52.0),
            (80.0, 60.0),
            (0.0, 60.0),
        ];
        Traced {
            outline: crate::shape_pack::Outline {
                loops: vec![(points.map(Point::from).to_vec(), true)],
            },
            tolerance_mm: 0.0,
        }
    }

    /// Packs `pieces` without a turn into `area`.
    fn best(pieces: &[Traced], area: Rect, work: u64, stop: &dyn Fn() -> bool) -> Better<usize> {
        let items: Vec<PackItem<usize>> = (pieces.iter().enumerate())
            .map(|(key, p)| PackItem {
                key,
                bounds: p.outline.bounds().unwrap(),
                turned: None,
            })
            .collect();
        let shaped = |p: &Traced| Shaped {
            traced: p.clone(),
            turned: [None; 3],
        };
        let by_shape = ByShape {
            shapes: pieces.iter().map(shaped).enumerate().collect(),
            work: Work(work),
            stop,
        };
        let spacing = Spacing {
            mm: 2.0,
            tolerance_mm: 0.0,
        };
        let none: (&[Vec<Rect>], &[Vec<Obstacle>]) = (&[Vec::new()], &[Vec::new()]);
        let best = better_of_both(&items, none, |_| 0, area, spacing, &by_shape);
        // By boxes it is always the same as without shapes.
        if best.fit_used == Fit::Boxes {
            let packing = pack_on_sheets(&items, none.0, |_| 0, area, 2.0);
            let boxes = by_boxes(&items, packing, |_| None);
            assert_eq!(best.places, boxes.places);
            assert_eq!(best.did_not_fit, boxes.did_not_fit);
        }
        best
    }

    #[test]
    fn the_shorter_one_wins_and_a_tie_is_by_boxes() {
        let small = Traced::of_box(Rect::new(0.0, 0.0, 60.0, 36.0));
        let won = best(&[cee(), small.clone()], AREA, ONCE.0, &never);
        assert_eq!(
            (won.fit_used, won.why_boxes, won.more),
            (Fit::Shapes, None, 0)
        );
        assert_eq!((won.bottom, won.shorter_mm), (60.0, 38.0));
        assert!(won.work_done > Work(0));
        // On a wide sheet they stand side by side, which is as short.
        let wide = Rect::new(0.0, 0.0, 300.0, 300.0);
        let tie = best(&[cee(), small], wide, ONCE.0, &never);
        assert_eq!(tie.why_boxes, Some(WhyBoxes::NotBetter));
        assert_eq!(tie.fit_used, Fit::Boxes);
    }

    #[test]
    fn fewer_left_over_beats_shorter() {
        // By boxes only the wide one fits; by shape the "C" with a piece in
        // its bay is longer than that and holds more.
        let area = Rect::new(0.0, 0.0, 90.0, 60.0);
        let pieces = [cee(), Traced::of_box(Rect::new(0.0, 0.0, 60.0, 36.0))];
        let won = best(&pieces, area, ONCE.0, &never);
        assert_eq!((won.fit_used, won.more), (Fit::Shapes, 1));
        assert_eq!((won.shorter_mm, won.did_not_fit.len()), (0.0, 0));
        // By boxes the longest one was left over, so what is there is shorter.
        assert!(won.bottom > 59.0);
    }

    #[test]
    fn without_a_whole_pass_or_after_a_stop_it_is_by_boxes() {
        let pieces = [cee(), Traced::of_box(Rect::new(0.0, 0.0, 60.0, 36.0))];
        let little = best(&pieces, AREA, 100, &never);
        assert_eq!(little.why_boxes, Some(WhyBoxes::TooMuchWork));
        let stopped = best(&pieces, AREA, ONCE.0, &|| true);
        assert_eq!(stopped.why_boxes, Some(WhyBoxes::Stopped));
    }

    /// Each piece goes by the cuts of its own sheet, at their distance, and by
    /// the objects that stay, at the spacing.
    #[test]
    fn a_piece_keeps_clear_of_the_cuts_of_its_own_sheet() {
        let area = Rect::new(0.0, 0.0, 100.0, 300.0);
        let small = Rect::new(0.0, 0.0, 40.0, 20.0);
        let cut = Traced {
            tolerance_mm: 0.05,
            ..cee()
        };
        let earlier = EarlierCuts {
            distance: 5.0,
            sheets: vec![vec![Rect::new(0.0, 0.0, 80.0, 60.0)], Vec::new()],
            pieces: vec![vec![Arc::new(cut)], Vec::new()],
            of: BTreeMap::from([(1, 0), (2, 1)]),
            as_one: false,
        };
        let object = |key: u32, b: Rect| AutoObject {
            key,
            visible: true,
            bounds: Some(b),
            may_turn: false,
            turned_bounds: None,
            frame: None,
        };
        let stay = small + Vec2::new(0.0, 100.0);
        let objects = [object(1, small), object(2, small), object(3, stay)];
        let by_shape = ByShape {
            shapes: BTreeMap::new(),
            work: ONCE,
            stop: &never,
        };
        let plan = crate::placement::auto_arrange_by(
            &objects,
            &[1, 2],
            (area, 2.0),
            false,
            &earlier,
            Some(&by_shape),
        );
        assert_eq!((plan.fit_used, plan.fixed), (Fit::Shapes, vec![3]));
        let at = |key: u32| {
            let own = plan.moves.iter().find(|(k, _)| *k == key).unwrap();
            small + own.1
        };
        // In the bay, 5 mm and the error of the file from its lines.
        let first = at(1);
        assert!(
            (first.x0 - 13.05).abs() < 1e-3 && first.y0 >= 13.05 - 1e-6,
            "{first:?}"
        );
        assert!(first.y1 <= 52.0 - 5.05 + 1e-6, "{first:?}");
        // The other one is on another sheet, where the cut is not; it only
        // keeps 2 mm from the first.
        let second = at(2);
        assert!(second.x0 < 80.0 && second.y1 < 60.0, "{second:?}");
        let gap = (second.y0 - first.y1).max(first.y0 - second.y1);
        let gap = gap.max(second.x0 - first.x1).max(first.x0 - second.x1);
        assert!((2.0 - 1e-6..5.0).contains(&gap), "{gap}");
    }

    #[test]
    fn an_outline_is_made_once_and_never_for_another_shape() {
        use flatcraft_core::document::{CutMode, CutOptions};
        use flatcraft_core::transform::Transform;
        let path = |d: &str| Arc::new(vec![drawn(d)]);
        let shape = path("M0 0H20V4H4V30H0Z");
        let b = Rect::new(0.0, 0.0, 20.0, 30.0);
        let object = |shape: &Arc<Vec<CutPath>>, t: Transform, cut: CutOptions| {
            Object::shape_only(Arc::clone(shape), b, t, cut)
        };
        let place = |x: f64| Transform {
            center_mm: Point::new(x, 50.0),
            ..Transform::default()
        };
        let (kept, knife) = (Outlines::default(), Knife::default());
        let made = |o: &Object| {
            let before = TRACED.with(std::cell::Cell::get);
            let own = kept.of(o, knife).unwrap();
            // As one that is made anew.
            assert_eq!(own, Outlines::default().of(o, knife).unwrap());
            TRACED.with(std::cell::Cell::get) - before - 1
        };
        let cut = CutOptions::default();
        assert_eq!(made(&object(&shape, place(0.0), cut)), 1);
        // Elsewhere, and a copy.
        assert_eq!(made(&object(&shape, place(70.0), cut)), 0);
        let of = |change: fn(&mut Transform)| {
            let mut t = place(0.0);
            change(&mut t);
            t
        };
        let lines = CutOptions {
            mode: CutMode::AllLines,
            ..cut
        };
        for o in [
            object(&shape, of(|t| t.scale_x = 2.0), cut),
            object(&shape, of(|t| t.rotation_deg = 30.0), cut),
            object(&shape, of(|t| t.mirror = true), cut),
            object(&shape, place(0.0), lines),
        ] {
            assert_eq!(made(&o), 1);
            assert_eq!(made(&o), 0);
        }
        drop(shape);
        // The room of the first may be taken by the next one.
        for n in 0..50 {
            let other = path(&format!("M0 0H20V4H{}V30H0Z", 5 + n % 9));
            made(&object(&other, place(0.0), cut));
        }
    }

    /// A shape of `points` points in a box of 40 x 40.
    fn jagged(points: usize) -> CutPath {
        let mut d = String::from("M0 40");
        for n in 0..points {
            let x = 40.0 * n as f64 / (points - 1) as f64;
            d += &format!("L{x} {}", if n % 2 == 0 { 0 } else { 10 });
        }
        drawn(&(d + "L40 40Z"))
    }

    fn lying(shape: Vec<CutPath>) -> Object {
        let b = Rect::new(0.0, 0.0, 40.0, 40.0);
        Object::shape_only(Arc::new(shape), b, Default::default(), Default::default())
    }

    /// The answer about a shape is never taken for one that got its place in the
    /// memory, also when its outline is forgotten already.
    #[test]
    fn an_answer_is_never_for_another_shape() {
        let (kept, sheet) = (Outlines::default(), Arc::new(Known::nothing()));
        let mut o = lying(vec![drawn("M0 0H40V40H0Z")]);
        let ask = |o: &Object, says: bool| {
            let mut asked = false;
            let near = kept.is_near((o, Knife::default()), None, (&sheet, 5.0), |_| {
                asked = true;
                says
            });
            (near, asked)
        };
        assert_eq!(ask(&o, true), (true, true));
        assert_eq!(ask(&o, false), (true, false), "known");
        // The outline holds on to the place in the memory too.
        kept.kept().traced = Recent::new(MOST_KEPT, MOST_POINTS);
        // Written over where it lies, when nothing else holds on to it.
        Arc::make_mut(&mut o.geometry)[0] = drawn("M0 0H40V40H30V9H0Z");
        assert_eq!(ask(&o, false), (false, true));
    }

    /// One outline that is too large to be kept leaves the others there.
    #[test]
    fn a_very_large_outline_throws_no_other_out() {
        let kept = Outlines::default();
        kept.kept().traced = Recent::new(MOST_KEPT, 100);
        let mut all: Vec<Object> = (4..9).map(|n| lying(vec![jagged(n)])).collect();
        all.push(lying(vec![jagged(300)]));
        let made = || {
            let before = TRACED.with(std::cell::Cell::get);
            for o in &all {
                kept.of(o, Knife::default()).unwrap();
            }
            TRACED.with(std::cell::Cell::get) - before
        };
        assert_eq!(made(), 6);
        assert_eq!(made(), 1, "only the large one");
        assert_eq!(made(), 1);
    }

    /// The lines held against an earlier cut are the ones made where it lies.
    #[test]
    fn the_lines_of_an_object_go_with_it() {
        let knife = Knife::default();
        for (d, cut) in [
            ("M0 0C10 -8 25 9 20 20S3 31 0 12Z", true),
            ("M0 0L20 7 3 14", true),
            // Nothing at all.
            ("", false),
        ] {
            let mut path = drawn(d);
            path.paint.fill = Some(flatcraft_core::geometry::FillRule::NonZero);
            let b = Rect::new(0.0, 0.0, 20.0, 30.0);
            let paths = if cut { vec![path] } else { Vec::new() };
            let t = flatcraft_core::transform::Transform {
                center_mm: Point::new(140.3, 77.7),
                rotation_deg: 33.0,
                ..Default::default()
            };
            let outlines = flatcraft_core::document::CutOptions {
                mode: flatcraft_core::document::CutMode::ObjectOutlines,
                ..Default::default()
            };
            let o = Object::shape_only(Arc::new(paths), b, t, outlines);
            let there = cut_outline(&o, knife).map(Traced::simple);
            let own = Outlines::default().lines(&o, knife);
            assert_eq!((there.is_some(), own.is_some()), (cut, cut), "{d}");
            let (Some(there), Some(own)) = (there, own) else {
                continue;
            };
            assert_eq!(there.tolerance_mm, own.tolerance_mm);
            let points = |t: &Traced| -> Vec<Point> {
                let loops = t.outline.loops.iter();
                loops.flat_map(|l| l.0.iter().copied()).collect()
            };
            let (there, own) = (points(&there), points(&own));
            assert_eq!(there.len(), own.len(), "{d}");
            let off = there.iter().zip(&own).map(|(a, b)| a.distance(*b));
            assert!(off.fold(0.0, f64::max) < 1e-9, "{d}");
        }
    }

    /// Whatever an object is cut as, its outline fills the box that the
    /// packing by boxes has, at every turn.
    #[test]
    fn the_box_and_the_outline_are_of_the_same_geometry() {
        use flatcraft_core::document::{CutMode, CutOptions, StrokeMode};
        use flatcraft_core::geometry::{Cap, FillRule, Join, Paint, StrokeInfo};
        use flatcraft_core::transform::Transform;
        let paths = [
            "M0 0H20V4H4V30H0Z",
            "M0 0C10 -8 25 9 20 20S3 31 0 12Z M5 5H8V8H5Z",
            "M0 0L20 7 3 14",
            // A sliver that no blade cuts, beside a square.
            "M0 0H10V10H0Z M12 0H30V0.02H12Z",
            "M0 0A9 5 0 1 0 18 0",
        ];
        let knife = Knife::default();
        let mut looked = 0;
        for d in paths {
            for mode in [
                CutMode::AllLines,
                CutMode::ObjectOutlines,
                CutMode::MergedOutline,
                CutMode::VisibleOutline,
            ] {
                for (fill, width) in [(true, 0.0), (false, 0.0), (true, 3.0), (false, 3.0)] {
                    let path = CutPath {
                        paint: Paint {
                            fill: fill.then_some(FillRule::NonZero),
                            stroke: (width > 0.0).then_some(StrokeInfo {
                                width_mm: width,
                                cap: Cap::Square,
                                join: Join::Miter { limit: 4.0 },
                            }),
                        },
                        ..drawn(d)
                    };
                    let b = path.path.control_box();
                    let cut = CutOptions {
                        mode,
                        strokes: StrokeMode::Outline,
                        ..CutOptions::default()
                    };
                    for deg in [0.0, 33.0, 90.0, 180.0, 270.0] {
                        let t = Transform {
                            center_mm: Point::new(40.0, 60.0),
                            rotation_deg: deg,
                            mirror: deg > 100.0,
                            ..Transform::default()
                        };
                        let shape = Arc::new(vec![path.clone()]);
                        let o = Object::shape_only(shape, b, t, cut);
                        let bounds = arrange_bounds(&o, knife).unwrap();
                        let own = Outlines::default().of(&o, knife).unwrap();
                        let lines = own.outline.bounds().unwrap();
                        let off = own.tolerance_mm + 1e-9;
                        let apart = [
                            bounds.x0 - lines.x0,
                            bounds.y0 - lines.y0,
                            bounds.x1 - lines.x1,
                            bounds.y1 - lines.y1,
                        ];
                        let same = apart.iter().all(|d| d.abs() <= off);
                        assert!(same, "{d} {mode:?} {fill} {width} {deg}: {apart:?}");
                        looked += 1;
                    }
                }
            }
        }
        assert!(looked >= 400, "{looked}");
    }
}
