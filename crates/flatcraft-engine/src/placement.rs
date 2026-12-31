//! Where moves, rotations and patterns put objects: pure functions that
//! the commands use and the window's ghost preview uses too, so the
//! preview and the result cannot differ.
//!
//! Units mm, origin the 0,0 of the grid printed on the mat, x right, y
//! down. Positive angles turn clockwise on screen (y points down), as
//! `object.rotate` does.

use std::collections::BTreeMap;
use std::sync::Arc;

use flatcraft_core::auto_arrange::Fit;
use kurbo::{Point, Rect, Vec2};

use crate::by_shape::{Better, ByShape, WhyBoxes, better_on_sheets, by_boxes};
use crate::cutgeom::Traced;
use crate::shape_pack::Work;

/// Sine and cosine of `degrees`, exact at multiples of 90 degrees, so a
/// quarter turn lands centres on round numbers.
pub fn sin_cos_deg(degrees: f64) -> (f64, f64) {
    let quarter = degrees / 90.0;
    if quarter == quarter.round() {
        match (quarter.round() as i64).rem_euclid(4) {
            0 => (0.0, 1.0),
            1 => (1.0, 0.0),
            2 => (0.0, -1.0),
            _ => (-1.0, 0.0),
        }
    } else {
        degrees.to_radians().sin_cos()
    }
}

/// `p` turned about `pivot` by `degrees`, clockwise on screen.
pub fn rotate_about(p: Point, pivot: Point, degrees: f64) -> Point {
    let (sin, cos) = sin_cos_deg(degrees);
    let d = p - pivot;
    pivot + Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos)
}

/// The mean of `centres`: the point a group rotate or mirror turns about.
/// `None` for no centres.
pub fn mean_centre(centres: &[Point]) -> Option<Point> {
    let n = centres.len() as f64;
    (n > 0.0).then(|| {
        let sum = centres.iter().fold(Vec2::ZERO, |acc, c| acc + c.to_vec2());
        (sum / n).to_point()
    })
}

/// The centres after `object.rotate` by `degrees`. With `each` (or one
/// object) every centre stays; else they turn about their mean.
pub fn rotated_centres(centres: &[Point], degrees: f64, each: bool) -> Vec<Point> {
    let pivot = if each || centres.len() < 2 {
        None
    } else {
        mean_centre(centres)
    };
    centres
        .iter()
        .map(|c| pivot.map_or(*c, |p| rotate_about(*c, p, degrees)))
        .collect()
}

/// One unit of a rotate: something that turns as one piece (an object,
/// or a whole group), with the centre it turns about on its own and the
/// centres of its objects.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnUnit {
    /// An object's own centre; a group's box centre.
    pub centre: Point,
    pub members: Vec<Point>,
}

/// The centres of the objects of `units` after `object.rotate` by
/// `degrees`, unit by unit. With `each` (or one unit) every unit turns
/// about its own centre; else all turn about the mean of the unit
/// centres. A unit of one object at its own centre stays where it is, so
/// without groups this is [`rotated_centres`].
pub fn rotated_units(units: &[TurnUnit], degrees: f64, each: bool) -> Vec<Vec<Point>> {
    let centres: Vec<Point> = units.iter().map(|u| u.centre).collect();
    let pivot = if each || units.len() < 2 {
        None
    } else {
        mean_centre(&centres)
    };
    units
        .iter()
        .map(|u| {
            let p = pivot.unwrap_or(u.centre);
            u.members
                .iter()
                .map(|c| {
                    if pivot.is_none() && *c == u.centre {
                        *c
                    } else {
                        rotate_about(*c, p, degrees)
                    }
                })
                .collect()
        })
        .collect()
}

/// Where an object of a unit goes when the unit's copy is `to` (see
/// [`circular_copies`] of the unit centre `unit_centre`): the object
/// keeps its place in the unit, turned with it.
pub fn carried(member: Point, unit_centre: Point, to: Turned) -> Point {
    rotate_about(member, unit_centre, to.rotate_deg) + (to.center - unit_centre)
}

/// The offsets of `count` copies, each one `step` further than the one
/// before: copy k (1-based) moves by k times `step`. `object.duplicate`
/// with a count uses it.
pub fn step_offsets(step: Vec2, count: u32) -> Vec<Vec2> {
    (1..=count).map(|k| step * f64::from(k)).collect()
}

/// Grid cell (column, row) of copy `k` (1-based) in rows of `columns`
/// cells; the original is cell 0. `None` columns is one row.
pub fn grid_cell(columns: Option<u32>, k: u32) -> (u32, u32) {
    match columns {
        None => (k, 0),
        Some(c) => {
            let c = c.max(1);
            (k % c, k / c)
        }
    }
}

/// The offsets of `count` copies in a row (`columns` `None`) or in rows of
/// `columns` cells, laid out by the original's bounding box `bounds` plus
/// the gaps. `object.copies` uses it.
pub fn grid_offsets(
    bounds: Rect,
    columns: Option<u32>,
    count: u32,
    gap_x: f64,
    gap_y: f64,
) -> Vec<Vec2> {
    let (step_x, step_y) = (bounds.width() + gap_x, bounds.height() + gap_y);
    (1..=count)
        .map(|k| {
            let (col, row) = grid_cell(columns, k);
            // From the original each time, so rounding does not add up.
            Vec2::new(f64::from(col) * step_x, f64::from(row) * step_y)
        })
        .collect()
}

/// True when `total_deg` is a full turn: then the instances share it out
/// evenly, else the first and the last instance sit at the ends of the arc.
fn full_turn(total_deg: f64) -> bool {
    (total_deg.abs() - 360.0).abs() < 1e-9
}

/// The angles of the copies of a circular pattern of `instances` (the
/// original included, so `instances - 1` copies). A full turn (360 or
/// -360) divides by `instances`, so the last copy does not land on the
/// original; a smaller arc divides by `instances - 1`, so the last copy
/// sits at its end. 4 over 360 gives 90, 180, 270; 3 over 180 gives 90,
/// 180.
pub fn circular_angles(instances: u32, total_deg: f64) -> Vec<f64> {
    if instances < 2 {
        return Vec::new();
    }
    let parts = if full_turn(total_deg) {
        instances
    } else {
        instances - 1
    };
    let step = total_deg / f64::from(parts);
    (1..instances).map(|k| step * f64::from(k)).collect()
}

/// One copy of a circular pattern: where its centre goes and how much its
/// rotation grows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Turned {
    pub center: Point,
    pub rotate_deg: f64,
}

/// The copies of an object with centre `center` in a circular pattern
/// about `pivot`: one per angle of [`circular_angles`]. With
/// `rotate_copies` each copy also turns by its angle, else it keeps the
/// original's rotation.
pub fn circular_copies(
    center: Point,
    pivot: Point,
    instances: u32,
    total_deg: f64,
    rotate_copies: bool,
) -> Vec<Turned> {
    circular_angles(instances, total_deg)
        .into_iter()
        .map(|a| Turned {
            center: rotate_about(center, pivot, a),
            rotate_deg: if rotate_copies { a } else { 0.0 },
        })
        .collect()
}

/// The default centre of a circular pattern: the centre of the common
/// bounding box of the objects (what the window shows as the selection
/// box). `None` for no boxes.
pub fn pattern_centre(boxes: &[Rect]) -> Option<Point> {
    boxes
        .iter()
        .copied()
        .reduce(|a, b| a.union(b))
        .map(|r| r.center())
}

/// Slack when checking that a box fits the area.
const FIT_EPS: f64 = 1e-9;

/// How far a box may reach past the room it goes into and still fit, in
/// [`pack`] and in the grid of an Auto-arrange or Auto-copy group, mm.
/// Sizes carry float noise (an imported 10 mm square is 10.00000028 mm
/// wide), and a frame sized exactly for N boxes must hold N. Far below
/// the plotter's step of 0.05 mm. The same as the cutting area's slack
/// ([`crate::commands::AREA_SLACK_MM`]), so a frame that ends on the
/// area's edge holds an exact fit that is still inside the area.
pub const FRAME_FIT_MM: f64 = crate::commands::AREA_SLACK_MM;

/// The smallest width and height a box takes while packing, mm: a line
/// with no height still takes a hair, so the next one does not land on it.
const MIN_EXTENT: f64 = 1e-3;

/// One object as Arrange once (`arrange.auto`) sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoObject<K> {
    pub key: K,
    pub visible: bool,
    /// Its bounding box on the mat, `None` while it has no cut geometry.
    pub bounds: Option<Rect>,
    /// Whether Arrange once may turn it by 90 degrees (not a test
    /// pattern, nor a group holding one).
    pub may_turn: bool,
    /// Its true box on the mat after a turn by [`AUTO_TURN_DEG`] about the
    /// centre of `bounds` (see [`turned_box`]), `None` when it has no box
    /// or the caller does not turn. The packer reserves this box, not the
    /// swapped one.
    pub turned_bounds: Option<Rect>,
    /// The Auto-arrange group the object lies in (at any depth) and that
    /// group's frame; `None` for every other object. [`auto_units`] packs
    /// such a group by its frame, and never turns it.
    pub frame: Option<(K, Rect)>,
}

/// What Arrange once does: the move of each packed object, the objects
/// that stay because they do not fit or have no box (`did_not_fit`), the
/// objects that stay where they are and are packed around (`fixed`), and
/// the chosen objects that stay because they are hidden (`hidden`).
///
/// `turned` are the packed objects that first turn, each with the centre of
/// its box that it turns about and the degrees clockwise (see [`auto_turn`]);
/// their move in `moves` applies after the turn. By boxes that is always
/// [`AUTO_TURN_DEG`].
#[derive(Debug, Clone, PartialEq)]
pub struct AutoPlan<K> {
    pub moves: Vec<(K, Vec2)>,
    pub did_not_fit: Vec<K>,
    pub fixed: Vec<K>,
    pub hidden: Vec<K>,
    pub turned: Vec<(K, Point, f64)>,
    /// What it is packed by. Shapes only when they were better.
    pub fit_used: Fit,
    /// Why it is by boxes when shapes were asked for.
    pub why_boxes: Option<WhyBoxes>,
    /// How much shorter it is than by boxes, mm, when as many fit.
    pub shorter_mm: f64,
    /// How many more fit than by boxes.
    pub more: usize,
    /// What packing by shape took.
    pub work_done: Work,
}

impl<K: PartialEq> AutoPlan<K> {
    /// The centre `key` turns about and by how many degrees, `None` when it
    /// does not turn.
    pub fn turn_of(&self, key: &K) -> Option<(Point, f64)> {
        let own = self.turned.iter().find(|(k, ..)| k == key);
        own.map(|(_, centre, deg)| (*centre, *deg))
    }
}

/// The quarter turn of Arrange once, degrees clockwise on screen.
pub const AUTO_TURN_DEG: f64 = 90.0;

/// The centres of the objects `members` of a unit after Arrange once
/// turns the unit by `deg` about its box centre `centre`:
/// [`rotated_units`] for that one unit, as `object.rotate` turns it. The
/// command and the window's preview both use it with [`AUTO_TURN_DEG`];
/// an Auto-arrange group turns a unit back with `-AUTO_TURN_DEG`.
pub fn auto_turn(centre: Point, members: &[Point], deg: f64) -> Vec<Point> {
    let unit = TurnUnit {
        centre,
        members: members.to_vec(),
    };
    rotated_units(&[unit], deg, false).remove(0)
}

/// The true box on the mat of an object with box `bounds` and centre
/// `centre` after Arrange once turns it about the centre of `bounds`:
/// `centred_turned`, its turned box with its centre at 0,0, moved to
/// where [`auto_turn`] takes the centre.
pub fn turned_box(bounds: Rect, centre: Point, centred_turned: Rect) -> Rect {
    centred_turned + auto_turn(bounds.center(), &[centre], AUTO_TURN_DEG)[0].to_vec2()
}

/// `turned` (a box turned by `deg` about `from`) as turned about `to`
/// instead: the two turns differ by a move of `(to - from) - R(to - from)`.
pub(crate) fn repivot(turned: Rect, from: Point, to: Point, deg: f64) -> Rect {
    let v = to - from;
    let r = rotate_about(v.to_point(), Point::ORIGIN, deg).to_vec2();
    turned + (v - r)
}

/// Arrange once: which objects are packed and where they go. The command
/// and the window's preview both use it, so they cannot differ.
///
/// `chosen` are the objects to pack (the selection or the given ids);
/// empty means every visible object. Hidden objects are neither packed
/// nor packed around; chosen ones are listed in `hidden`. Every other visible object with a box is fixed: the
/// packed ones keep `spacing` mm from it and never overlap it. A chosen
/// object without a box cannot be placed and is listed in `did_not_fit`.
///
/// With `allow_turning`, an object that may turn (see
/// [`AutoObject::may_turn`]) and has a turned box is also tried turned by
/// 90 degrees clockwise about its box centre, taking the room of its true
/// turned box (see [`pack`] for when the turn wins).
///
/// Nothing that is packed comes nearer to `earlier` than its distance. A
/// design placed as one ([`EarlierCuts::as_one`]) moves only when all of it
/// finds room.
///
/// This is the one place that decides what is packed as one item.
pub fn auto_arrange<K: Copy + Ord>(
    objects: &[AutoObject<K>],
    chosen: &[K],
    area: Rect,
    spacing: f64,
    allow_turning: bool,
    earlier: &EarlierCuts<K>,
) -> AutoPlan<K> {
    let area = (area, spacing);
    auto_arrange_by(objects, chosen, area, allow_turning, earlier, None)
}

/// [`auto_arrange`] into `area` with `spacing` mm, and with `by_shape` also by
/// the real shapes ([`crate::by_shape`]): the better of the two. By shape a
/// piece that may turn is tried at every quarter turn. Without `by_shape`, and
/// where the shapes are not better, it is by boxes, the same to the last bit.
pub fn auto_arrange_by<K: Copy + Ord>(
    objects: &[AutoObject<K>],
    chosen: &[K],
    (area, spacing): (Rect, f64),
    allow_turning: bool,
    earlier: &EarlierCuts<K>,
    by_shape: Option<&ByShape<K>>,
) -> AutoPlan<K> {
    let mut items = Vec::new();
    // The true turned box of each item that may turn.
    let mut turned_boxes: Vec<(K, Rect)> = Vec::new();
    let mut obstacles = Vec::new();
    let mut fixed = Vec::new();
    let mut no_box = Vec::new();
    let mut hidden = Vec::new();
    for o in objects {
        let packed = chosen.is_empty() || chosen.contains(&o.key);
        if !o.visible {
            if !chosen.is_empty() && packed {
                hidden.push(o.key);
            }
            continue;
        }
        match (packed, o.bounds) {
            (true, Some(b)) => {
                let tb = o.turned_bounds.filter(|_| allow_turning && o.may_turn);
                if let Some(tb) = tb {
                    turned_boxes.push((o.key, tb));
                }
                items.push(PackItem {
                    key: o.key,
                    bounds: b,
                    turned: tb.map(|tb| tb.size().to_vec2()),
                });
            }
            (true, None) => no_box.push(o.key),
            (false, Some(b)) => {
                obstacles.push(b);
                fixed.push(o.key);
            }
            // Nothing to send, nothing to keep clear of.
            (false, None) => {}
        }
    }
    let turned_box = |key: &K| {
        let own = turned_boxes.iter().find(|(k, _)| k == key);
        own.map(|(_, tb)| *tb)
    };
    let cuts = earlier.all();
    let mut best = if !cuts.is_empty() && earlier.as_one {
        let cuts = (cuts.as_slice(), earlier.distance);
        let packing = pack_as_one(&items, &obstacles, area, spacing, cuts, true);
        Better {
            why_boxes: by_shape.map(|_| WhyBoxes::AsOne),
            ..by_boxes(&items, packing, turned_box)
        }
    } else {
        // The last list is for an item nobody knows the sheet of.
        let sheets = earlier.sheets.iter().chain([&cuts]);
        let taken: Vec<Vec<Rect>> = match cuts.is_empty() {
            true => vec![obstacles],
            false => sheets
                .map(|own| {
                    let off = keep_off(own, earlier.distance, spacing);
                    obstacles.iter().copied().chain(off).collect()
                })
                .collect(),
        };
        let of = |key: &K| {
            let known = earlier.of.get(key).copied();
            known
                .filter(|i| *i < taken.len())
                .unwrap_or(taken.len() - 1)
        };
        match by_shape {
            None => {
                let packing = pack_on_sheets(&items, &taken, of, area, spacing);
                by_boxes(&items, packing, turned_box)
            }
            Some(shapes) => {
                let stay = objects.iter().filter(|o| fixed.contains(&o.key));
                let stay: Vec<(K, Rect)> = stay.filter_map(|o| Some((o.key, o.bounds?))).collect();
                let around = (taken.as_slice(), stay.as_slice(), earlier);
                better_on_sheets(&items, around, of, (area, spacing), shapes)
            }
        }
    };
    let mut moves = Vec::with_capacity(best.places.len());
    let mut turned = Vec::new();
    for p in &best.places {
        moves.push((p.key, p.by));
        if p.turn_deg != 0.0
            && let Some(b) = items.iter().find(|i| i.key == p.key).map(|i| i.bounds)
        {
            turned.push((p.key, b.center(), p.turn_deg));
        }
    }
    no_box.append(&mut best.did_not_fit);
    AutoPlan {
        moves,
        did_not_fit: no_box,
        fixed,
        hidden,
        turned,
        fit_used: best.fit_used,
        why_boxes: best.why_boxes,
        shorter_mm: best.shorter_mm,
        more: best.more,
        work_done: best.work_done,
    }
}

/// What each object packs as in Arrange once, and the chosen items. With
/// a choice, what is chosen packs as the selection has it (a whole group as
/// one, a member picked inside a group alone, see `Tree::units`); every
/// other object packs or stays with its top-level group. With no choice,
/// each top-level group is one item. Returns the key of each of `leaves`
/// and the chosen keys. The command and the window both use it.
pub fn auto_keys(
    tree: &flatcraft_core::nodes::Tree,
    leaves: &[flatcraft_core::document::ObjectId],
    chosen: &[flatcraft_core::document::ObjectId],
) -> (
    Vec<flatcraft_core::document::ObjectId>,
    Vec<flatcraft_core::document::ObjectId>,
) {
    auto_keys_of(tree, leaves, tree.units(chosen))
}

/// [`auto_keys`] with the chosen units already worked out (the command
/// reads them from the ids it was given).
pub fn auto_keys_of(
    tree: &flatcraft_core::nodes::Tree,
    leaves: &[flatcraft_core::document::ObjectId],
    units: Vec<flatcraft_core::document::ObjectId>,
) -> (
    Vec<flatcraft_core::document::ObjectId>,
    Vec<flatcraft_core::document::ObjectId>,
) {
    let keys = leaves
        .iter()
        .map(|l| {
            units
                .iter()
                .copied()
                .find(|u| tree.within(*l, *u))
                .unwrap_or_else(|| tree.top(*l))
        })
        .collect();
    (keys, units)
}

/// Joins each linked outline with its sources for Arrange once, after
/// [`auto_keys`]: `order` are the leaves `keys` belongs to, `links` each
/// linked outline with its sources. Every source leaf, and every leaf
/// that shares its key (the rest of its group), takes its outline's key,
/// so the outline and its sources pack as one item, by the outline's box,
/// and move as one; a group never splits. Outlines with a shared source share one key (the
/// first one's). A chosen key that no leaf has any more is replaced by the
/// key that took its leaves, once. The command and the window both use it.
pub fn join_outlines(
    keys: &mut [flatcraft_core::document::ObjectId],
    chosen: &mut Vec<flatcraft_core::document::ObjectId>,
    order: &[flatcraft_core::document::ObjectId],
    links: &[(
        flatcraft_core::document::ObjectId,
        Vec<flatcraft_core::document::ObjectId>,
    )],
) {
    use flatcraft_core::document::ObjectId;
    let at = |id: ObjectId| order.iter().position(|l| *l == id);
    // Which key took the leaves of which, in the order it happened.
    let mut taken: Vec<(ObjectId, ObjectId)> = Vec::new();
    // The sources that took an outline's key already.
    let mut joined: Vec<ObjectId> = Vec::new();
    for (outline, sources) in links {
        let Some(oi) = at(*outline) else {
            continue;
        };
        let mut key = keys[oi];
        // An outline of a source that joined an earlier outline joins
        // that one's key, with everything that has its own key.
        if let Some(k) = sources
            .iter()
            .filter(|s| joined.contains(s))
            .find_map(|s| at(*s).map(|i| keys[i]))
            && k != key
        {
            for x in keys.iter_mut().filter(|x| **x == key) {
                *x = k;
            }
            taken.push((key, k));
            key = k;
        }
        for s in sources {
            let Some(si) = at(*s) else {
                continue;
            };
            // Everything with the source's key comes along, so a group
            // never splits.
            let from = keys[si];
            if from != key {
                for x in keys.iter_mut().filter(|x| **x == from) {
                    *x = key;
                }
                taken.push((from, key));
            }
            joined.push(*s);
        }
    }
    let old = std::mem::take(chosen);
    for mut k in old {
        // Follow what took it until a key some leaf still has.
        for _ in 0..taken.len() {
            if keys.contains(&k) {
                break;
            }
            match taken.iter().find(|(from, _)| *from == k) {
                Some(&(_, to)) => k = to,
                None => break,
            }
        }
        if !chosen.contains(&k) {
            chosen.push(k);
        }
    }
}

/// The Arrange once items of objects that may sit in groups: `leaves`
/// are the objects in document order with the key of what they pack as
/// (their top-level group, or themselves). A group packs as one item:
/// visible when any member is, its box the union of its visible members'
/// boxes, `None` when one of them has no box (it cannot be placed).
/// Objects in an Auto-arrange group ([`AutoObject::frame`]) count by
/// their group's frame instead, each frame once, and an item with one
/// never turns.
/// Without groups each object is its own item, unchanged. The command
/// and the window's preview both use it, so the boxes agree to the bit.
pub fn auto_units<K: Copy + Ord>(leaves: &[(K, AutoObject<K>)]) -> Vec<AutoObject<K>> {
    let mut order: Vec<K> = Vec::new();
    for (unit, _) in leaves {
        if !order.contains(unit) {
            order.push(*unit);
        }
    }
    order
        .into_iter()
        .map(|unit| {
            let members: Vec<&AutoObject<K>> = leaves
                .iter()
                .filter(|(u, _)| *u == unit)
                .map(|(_, o)| o)
                .collect();
            let visible = members.iter().any(|o| o.visible);
            // The members that count: the visible ones, or all when none is.
            let counted: Vec<&&AutoObject<K>> =
                members.iter().filter(|o| o.visible || !visible).collect();
            // Each Auto-arrange group's frame, once.
            let mut frames: Vec<(K, Rect)> = Vec::new();
            for (g, f) in counted.iter().filter_map(|o| o.frame) {
                if !frames.iter().any(|(k, _)| *k == g) {
                    frames.push((g, f));
                }
            }
            if !frames.is_empty() {
                let bounds = counted
                    .iter()
                    .filter(|o| o.frame.is_none())
                    .map(|o| o.bounds)
                    .chain(frames.iter().map(|(_, f)| Some(*f)))
                    .reduce(|a, b| a.zip(b).map(|(a, b)| a.union(b)))
                    .flatten();
                return AutoObject {
                    key: unit,
                    visible,
                    bounds,
                    may_turn: false,
                    turned_bounds: None,
                    frame: None,
                };
            }
            let bounds = counted
                .iter()
                .map(|o| o.bounds)
                .reduce(|a, b| a.zip(b).map(|(a, b)| a.union(b)))
                .flatten();
            // Each member's turned box, turned about the unit's box centre
            // instead of its own.
            let turned_bounds = bounds.and_then(|u| {
                counted
                    .iter()
                    .map(|o| {
                        Some(repivot(
                            o.turned_bounds?,
                            o.bounds?.center(),
                            u.center(),
                            AUTO_TURN_DEG,
                        ))
                    })
                    .reduce(|a, b| a.zip(b).map(|(a, b)| a.union(b)))
                    .flatten()
            });
            AutoObject {
                key: unit,
                visible,
                bounds,
                // A group turns only when every member may, and never
                // when it holds an Auto-arrange group.
                may_turn: members.iter().all(|o| o.may_turn && o.frame.is_none()),
                turned_bounds,
                frame: None,
            }
        })
        .collect()
}

/// What earlier cuts take, as Arrange once sees it: boxes on the mat that
/// nothing of the design lies on. Unlike an object of the design such a box
/// keeps a distance of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct EarlierCuts<K> {
    /// The least distance to each box, mm.
    pub distance: f64,
    /// The boxes of each sheet, or of several that an item is cut from.
    pub sheets: Vec<Vec<Rect>>,
    /// The lines of each of `sheets` for By shape, piece by piece.
    pub pieces: Vec<Vec<Arc<Traced>>>,
    /// Which of `sheets` each item keeps clear of. One that is not listed
    /// keeps clear of all.
    pub of: BTreeMap<K, usize>,
    /// The design is flipped as a whole when it is cut, so its pieces change
    /// sides: it is placed as one block where no earlier cut is.
    pub as_one: bool,
}

impl<K> Default for EarlierCuts<K> {
    fn default() -> Self {
        Self {
            distance: 0.0,
            sheets: Vec::new(),
            pieces: Vec::new(),
            of: BTreeMap::new(),
            as_one: false,
        }
    }
}

impl<K> EarlierCuts<K> {
    fn all(&self) -> Vec<Rect> {
        self.sheets.iter().flatten().copied().collect()
    }
}

/// `earlier` as obstacles for a search that keeps `spacing` from each: what
/// it finds is at least `distance` from every box, and may be exactly that.
/// A box thinner than what is taken off it keeps more.
pub fn keep_off(earlier: &[Rect], distance: f64, spacing: f64) -> Vec<Rect> {
    let by = distance - spacing;
    let grown = |b: &Rect| {
        let (x, y) = (by.max(-b.width() / 2.0), by.max(-b.height() / 2.0));
        b.inflate(x, y)
    };
    earlier.iter().map(grown).collect()
}

/// Whether `a` is nearer than `distance` to `b`, or on it. A box without
/// width or height counts like any other.
pub(crate) fn nearer(a: Rect, b: Rect, distance: f64) -> bool {
    a.x0 < b.x1 + distance
        && b.x0 < a.x1 + distance
        && a.y0 < b.y1 + distance
        && b.y0 < a.y1 + distance
}

/// The largest rects of `area` that are `distance` away from every box of
/// `earlier`.
fn clear_rects(area: Rect, earlier: &[Rect], distance: f64) -> Vec<Rect> {
    // Even a line that may be touched must not lie in one.
    let by = distance.max(MIN_EXTENT / 2.0);
    let mut free = vec![area];
    for b in earlier {
        take(&mut free, b.inflate(by, by));
    }
    free
}

/// [`pack`] of a design that is flipped as a whole when it is cut: into one
/// rect without an earlier cut, which also holds the `fixed` boxes, so both
/// sides are clear. The rect with the fewest items left over wins, then as in
/// [`pack`]. With `whole` all items are placed or none.
pub(crate) fn pack_as_one<K: Copy + Ord>(
    items: &[PackItem<K>],
    fixed: &[Rect],
    area: Rect,
    spacing: f64,
    (earlier, distance): (&[Rect], f64),
    whole: bool,
) -> Packing<K> {
    let hold = fixed.iter().copied().reduce(|a, b| a.union(b));
    let holds_fixed = |r: &Rect| {
        let r = r.inflate(FRAME_FIT_MM, FRAME_FIT_MM);
        hold.is_none_or(|h| holds(r, h))
    };
    let mut rects = clear_rects(area, earlier, distance);
    rects.retain(holds_fixed);
    rects.sort_by_key(|r| std::cmp::Reverse(snapped(r.width() * r.height())));
    rects.truncate(MOST_CLEAR_RECTS);
    let runs = rects.into_iter().map(|r| pack(items, fixed, r, spacing));
    let left = |p: &Packing<K>| (p.did_not_fit.len(), snapped(p.bottom), snapped(p.right));
    let best = runs
        .filter(|p| !whole || p.did_not_fit.is_empty())
        .min_by_key(left);
    best.unwrap_or_else(|| Packing {
        placed: Vec::new(),
        did_not_fit: items.iter().map(|i| i.key).collect(),
        bottom: area.y0,
        right: area.x0,
    })
}

/// How many of the largest free rects [`pack_as_one`] tries.
const MOST_CLEAR_RECTS: usize = 32;

/// True when `a` and `b` share some area (touching is not overlapping).
fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
}

/// True when `outer` holds all of `inner`.
fn holds(outer: Rect, inner: Rect) -> bool {
    outer.x0 <= inner.x0 && outer.y0 <= inner.y0 && outer.x1 >= inner.x1 && outer.y1 >= inner.y1
}

/// The free rects of a max-rects packer once `used` is taken: every free
/// rect `used` overlaps is replaced by the up to four largest rects
/// beside it, and rects inside another one are dropped. The order stays
/// fixed, so the result is deterministic.
fn take(free: &mut Vec<Rect>, used: Rect) {
    let mut kept = Vec::with_capacity(free.len());
    let mut new = Vec::new();
    for f in free.drain(..) {
        if !overlaps(f, used) {
            kept.push(f);
            continue;
        }
        let parts = [
            Rect::new(f.x0, f.y0, used.x0, f.y1),
            Rect::new(used.x1, f.y0, f.x1, f.y1),
            Rect::new(f.x0, f.y0, f.x1, used.y0),
            Rect::new(f.x0, used.y1, f.x1, f.y1),
        ];
        new.extend(
            parts
                .into_iter()
                .filter(|r| r.width() > 0.0 && r.height() > 0.0),
        );
    }
    // The kept rects did not hold each other before, so only the new
    // ones need checking: against the kept ones, and among themselves
    // (of two equal ones the first stays).
    let new_keep: Vec<bool> = (0..new.len())
        .map(|i| {
            !kept.iter().any(|k| holds(*k, new[i]))
                && !new
                    .iter()
                    .enumerate()
                    .any(|(j, n)| j != i && holds(*n, new[i]) && (*n != new[i] || j < i))
        })
        .collect();
    let new: Vec<Rect> = new
        .into_iter()
        .zip(new_keep)
        .filter_map(|(r, k)| k.then_some(r))
        .collect();
    kept.retain(|k| !new.iter().any(|n| holds(*n, *k)));
    kept.extend(new);
    *free = kept;
}

/// The grid heights and spots are compared on, mm: float noise below it
/// (the same box built two ways differs by a few ulps) never changes the
/// order or the spot.
const SNAP_MM: f64 = 1e-6;

/// `v` on the [`SNAP_MM`] grid, as a whole number to compare.
pub(crate) fn snapped(v: f64) -> i64 {
    (v / SNAP_MM).round() as i64
}

/// One box to pack. `turned` is its size when turned 90 degrees
/// clockwise; `None` means it may not turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackItem<K> {
    pub key: K,
    pub bounds: Rect,
    pub turned: Option<Vec2>,
}

/// Where [`pack`] put one item. `delta` moves the item's unturned box
/// top-left to its spot; when `turned`, the turned shape's top-left lands
/// at `bounds.origin() + delta`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed<K> {
    pub key: K,
    pub delta: Vec2,
    pub turned: bool,
}

/// The result of [`pack`]. `bottom` and `right` are the extent of the
/// placed boxes without spacing (`area.y0` and `area.x0` when nothing is
/// placed).
#[derive(Debug, Clone, PartialEq)]
pub struct Packing<K> {
    pub placed: Vec<Placed<K>>,
    pub did_not_fit: Vec<K>,
    pub bottom: f64,
    pub right: f64,
}

/// The orders [`pack`] tries the items in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackOrder {
    /// Height, largest first.
    Tallest,
    /// Width, largest first.
    Widest,
    /// Area, largest first.
    Largest,
    /// The longer side, largest first.
    Longest,
}

/// Every [`PackOrder`], in the order ties are settled.
pub const PACK_ORDERS: [PackOrder; 4] = [
    PackOrder::Tallest,
    PackOrder::Widest,
    PackOrder::Largest,
    PackOrder::Longest,
];

impl PackOrder {
    /// The sort key of an unturned box, largest first.
    pub(crate) fn key(self, b: Rect) -> i64 {
        match self {
            PackOrder::Tallest => snapped(b.height()),
            PackOrder::Widest => snapped(b.width()),
            PackOrder::Largest => snapped(b.width() * b.height()),
            PackOrder::Longest => snapped(b.width().max(b.height())),
        }
    }
}

#[cfg(test)]
thread_local! {
    /// The orders [`pack`] packed on this thread (skipped ones not counted).
    pub(crate) static PACK_ORDER_RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The obstacles taken out of the free space on this thread.
    static OBSTACLES_TAKEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// False turns the skip of repeated orders off, to compare against.
    static SKIP_REPEATS: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// True when [`pack`] skips an order that sorts the items like an earlier
/// one (always, outside tests).
#[cfg(not(test))]
fn skip_repeats() -> bool {
    true
}

#[cfg(test)]
fn skip_repeats() -> bool {
    SKIP_REPEATS.with(std::cell::Cell::get)
}

/// Packs `items` into `area` around the fixed `obstacles`: a max-rects
/// packer on bounding boxes. It packs in each of the [`PACK_ORDERS`]
/// (ties by key) and keeps the run with the fewest items left over, then
/// the lowest bottom, then the smallest right, then the earliest order
/// (all compared on the [`SNAP_MM`] grid). Each item goes to the free spot
/// nearest the top of the area, then nearest its left (of equal spots the
/// first free rect wins). An order that sorts the items exactly like an
/// earlier one is not packed again: its run would be the same. This
/// compares the sorted keys, so the keys of `items` must be unique. An
/// item that may turn is tried both ways; the turned shape wins only when
/// its spot is strictly nearer the top, or as high and strictly nearer
/// the left. Packed boxes keep `spacing` mm from
/// each other and from every obstacle; size never changes.
///
/// The spacing is added to the right and bottom of every box (packed or
/// obstacle) and of the area, so two boxes that touch after that are
/// exactly `spacing` apart, and a box may still touch the area's edge.
/// A box fits a free spot it is at most [`FRAME_FIT_MM`] too large for
/// (float noise), so it may reach that far over the area's edge or into
/// the spacing.
pub fn pack<K: Copy + Ord>(
    items: &[PackItem<K>],
    obstacles: &[Rect],
    area: Rect,
    spacing: f64,
) -> Packing<K> {
    pack_on_sheets(items, &[obstacles], |_| 0, area, spacing)
}

/// [`pack`] with several lists of obstacles: `of` says which one an item is
/// packed around. The items keep clear of each other whichever list they
/// have.
pub(crate) fn pack_on_sheets<K: Copy + Ord, O: AsRef<[Rect]>>(
    items: &[PackItem<K>],
    obstacles: &[O],
    of: impl Fn(&K) -> usize,
    area: Rect,
    spacing: f64,
) -> Packing<K> {
    let grow = |x0: f64, y0: f64, w: f64, h: f64| {
        Rect::new(
            x0,
            y0,
            x0 + (w + spacing).max(MIN_EXTENT),
            y0 + (h + spacing).max(MIN_EXTENT),
        )
    };
    let bin = Rect::new(area.x0, area.y0, area.x1 + spacing, area.y1 + spacing);
    // Once for all orders: there may be hundreds of obstacles.
    let around = |obstacles: &O| {
        let mut start = vec![bin];
        for o in obstacles.as_ref() {
            let g = grow(o.x0, o.y0, o.width(), o.height());
            if overlaps(g, bin) {
                #[cfg(test)]
                OBSTACLES_TAKEN.with(|c| c.set(c.get() + 1));
                take(&mut start, g);
            }
        }
        start
    };
    let start: Vec<Vec<Rect>> = obstacles.iter().map(around).collect();
    let mut best: Option<((usize, i64, i64), Packing<K>)> = None;
    // The key lists of the orders already packed: an order that sorts the
    // items the same way packs the same run, which can never be strictly
    // better, so it is skipped (identical boxes pack once, not four times).
    // Equal key lists mean the same order only because keys are unique.
    let mut packed: Vec<Vec<K>> = Vec::new();
    for order in PACK_ORDERS {
        let mut sorted: Vec<PackItem<K>> = items.to_vec();
        sorted.sort_by(|a, b| {
            order
                .key(b.bounds)
                .cmp(&order.key(a.bounds))
                .then(a.key.cmp(&b.key))
        });
        let keys: Vec<K> = sorted.iter().map(|i| i.key).collect();
        if skip_repeats() && packed.contains(&keys) {
            continue;
        }
        packed.push(keys);
        #[cfg(test)]
        PACK_ORDER_RUNS.with(|c| c.set(c.get() + 1));
        let mut free = start.clone();
        let mut run = Packing {
            placed: Vec::new(),
            did_not_fit: Vec::new(),
            bottom: area.y0,
            right: area.x0,
        };
        for item in sorted {
            let b = item.bounds;
            let own = of(&item.key);
            let spot_for = |w: f64, h: f64| {
                let size = grow(0.0, 0.0, w, h);
                let (gw, gh) = (size.width(), size.height());
                free[own]
                    .iter()
                    .filter(|f| f.width() + FRAME_FIT_MM >= gw && f.height() + FRAME_FIT_MM >= gh)
                    .map(|f| Point::new(f.x0, f.y0))
                    .min_by_key(|p| (snapped(p.y), snapped(p.x)))
                    .map(|p| (p, w, h))
            };
            let plain = spot_for(b.width(), b.height());
            let turned = item.turned.and_then(|t| spot_for(t.x, t.y));
            let (choice, is_turned) = match (plain, turned) {
                (Some(p), Some(t)) => {
                    let key = |s: &(Point, f64, f64)| (snapped(s.0.y), snapped(s.0.x));
                    if key(&t) < key(&p) {
                        (Some(t), true)
                    } else {
                        (Some(p), false)
                    }
                }
                (Some(p), None) => (Some(p), false),
                (None, Some(t)) => (Some(t), true),
                (None, None) => (None, false),
            };
            match choice {
                Some((p, w, h)) => {
                    let size = grow(0.0, 0.0, w, h);
                    let used = Rect::new(p.x, p.y, p.x + size.width(), p.y + size.height());
                    for free in &mut free {
                        take(free, used);
                    }
                    run.bottom = run.bottom.max(p.y + h);
                    run.right = run.right.max(p.x + w);
                    run.placed.push(Placed {
                        key: item.key,
                        delta: p - Point::new(b.x0, b.y0),
                        turned: is_turned,
                    });
                }
                None => run.did_not_fit.push(item.key),
            }
        }
        let score = (
            run.did_not_fit.len(),
            snapped(run.bottom),
            snapped(run.right),
        );
        // Strictly better only, so of equal runs the earliest order stays.
        if best.as_ref().is_none_or(|(s, _)| score < *s) {
            best = Some((score, run));
        }
    }
    best.expect("PACK_ORDERS is not empty").1
}

/// [`pack`] for items that may not turn: the move of each box that is
/// placed, and the keys of those that do not fit, in that order. See
/// [`pack`] for how the boxes are placed.
pub fn pack_around<K: Copy + Ord>(
    items: &[(K, Rect)],
    obstacles: &[Rect],
    area: Rect,
    spacing: f64,
) -> (Vec<(K, Vec2)>, Vec<K>) {
    let items: Vec<PackItem<K>> = items
        .iter()
        .map(|&(key, bounds)| PackItem {
            key,
            bounds,
            turned: None,
        })
        .collect();
    let packing = pack(&items, obstacles, area, spacing);
    (
        packing.placed.iter().map(|p| (p.key, p.delta)).collect(),
        packing.did_not_fit,
    )
}

/// How much closer than the gap [`free_spot`] still counts as the gap, mm
/// (float noise in placed bounds).
pub const GAP_EPS: f64 = 1e-6;

/// The most cells [`free_spot`] looks at; a larger area gets coarser steps.
const FREE_SPOT_CELLS: f64 = 1_000_000.0;

/// The grid [`free_spot`] and [`nearest_free_spot`] search: the corners a
/// box of some size may take in an area, on a 1 mm step (coarser for a
/// very large area), with the corners each taken box forbids marked in a
/// 2D difference array.
struct FreeGrid {
    origin: Point,
    step: f64,
    nx: usize,
    ny: usize,
    diff: Vec<i32>,
}

impl FreeGrid {
    /// `None` when a box of `size` does not fit in `area` at all.
    fn new(area: Rect, taken: &[Rect], size: Vec2, gap: f64) -> Option<Self> {
        let (room_x, room_y) = (area.width() - size.x, area.height() - size.y);
        if !(room_x >= -FIT_EPS && room_y >= -FIT_EPS) {
            return None;
        }
        let room_x = room_x.max(0.0);
        let room_y = room_y.max(0.0);
        let mut step = 1.0_f64;
        let cells = |step: f64| ((room_x / step).floor() + 1.0) * ((room_y / step).floor() + 1.0);
        if cells(step) > FREE_SPOT_CELLS {
            step = (room_x * room_y / FREE_SPOT_CELLS).sqrt().ceil().max(1.0);
        }
        let nx = (room_x / step + FIT_EPS).floor() as usize + 1;
        let ny = (room_y / step + FIT_EPS).floor() as usize + 1;
        // diff[(nx + 1) * j + i]
        let w = nx + 1;
        let mut diff = vec![0i32; w * (ny + 1)];
        // Cells i with lo < x0 + i * step < hi: a box `gap` away is fine,
        // also when float noise makes it a hair closer ([`GAP_EPS`]).
        let span = |lo: f64, hi: f64, origin: f64, n: usize| -> Option<(usize, usize)> {
            let (lo, hi) = (lo + GAP_EPS, hi - GAP_EPS);
            let a = ((lo - origin) / step).floor() + 1.0;
            let b = ((hi - origin) / step).ceil() - 1.0;
            let a = a.max(0.0);
            let b = b.min(n as f64 - 1.0);
            (a <= b).then_some((a as usize, b as usize))
        };
        for r in taken {
            let xs = span(r.x0 - gap - size.x, r.x1 + gap, area.x0, nx);
            let ys = span(r.y0 - gap - size.y, r.y1 + gap, area.y0, ny);
            if let (Some((i0, i1)), Some((j0, j1))) = (xs, ys) {
                diff[w * j0 + i0] += 1;
                diff[w * j0 + i1 + 1] -= 1;
                diff[w * (j1 + 1) + i0] -= 1;
                diff[w * (j1 + 1) + i1 + 1] += 1;
            }
        }
        Some(Self {
            origin: Point::new(area.x0, area.y0),
            step,
            nx,
            ny,
            diff,
        })
    }

    /// The free corners, row by row from the top-left, until `visit`
    /// returns `Some`: prefix sums, a cell is free when its sum is 0.
    fn scan<T>(&self, mut visit: impl FnMut(Point) -> Option<T>) -> Option<T> {
        let w = self.nx + 1;
        let mut above = vec![0i32; self.nx];
        for j in 0..self.ny {
            let mut run = 0;
            for (i, col) in above.iter_mut().enumerate() {
                run += self.diff[w * j + i];
                *col += run;
                if *col == 0 {
                    let p = Point::new(
                        self.origin.x + i as f64 * self.step,
                        self.origin.y + j as f64 * self.step,
                    );
                    if let Some(t) = visit(p) {
                        return Some(t);
                    }
                }
            }
        }
        None
    }
}

/// The top-left corner of the first spot, reading the area row by row from
/// its top-left on a 1 mm grid (coarser for a very large area), where a box
/// of `size` lies inside `area` and keeps at least `gap` mm from every box
/// in `taken`. `None` when there is no such spot.
///
/// The forbidden corners of each taken box are marked in a 2D difference
/// array, so the search costs one pass over the grid plus one step per box,
/// however many objects lie on the mat.
pub fn free_spot(area: Rect, taken: &[Rect], size: Vec2, gap: f64) -> Option<Point> {
    FreeGrid::new(area, taken, size, gap)?.scan(Some)
}

/// The top-left of the spot on `free_spot`'s grid where a box of `size`
/// lies inside `area`, keeps `gap` from every box in `taken`, and is
/// nearest to `from` (straight-line distance of the top-left corners;
/// ties: smaller y, then smaller x). None when there is no such spot.
///
/// Distances are compared on the [`SNAP_MM`] grid, so float noise never
/// breaks a tie.
pub fn nearest_free_spot(
    area: Rect,
    taken: &[Rect],
    size: Vec2,
    gap: f64,
    from: Point,
) -> Option<Point> {
    let grid = FreeGrid::new(area, taken, size, gap)?;
    let mut best: Option<((i64, i64, i64), Point)> = None;
    grid.scan::<()>(|p| {
        let key = (snapped((p - from).hypot()), snapped(p.y), snapped(p.x));
        if best.is_none_or(|(k, _)| key < k) {
            best = Some((key, p));
        }
        None
    });
    best.map(|(_, p)| p)
}

/// A row of [`side_by_side`]: where the next box goes, and how high the row
/// is so far.
#[derive(Debug, Clone, Copy)]
struct Row {
    x: f64,
    y: f64,
    height: f64,
    /// A box lies in it.
    filled: bool,
}

impl Row {
    fn top(area: Rect) -> Self {
        Self {
            x: area.x0,
            y: area.y0,
            height: 0.0,
            filled: false,
        }
    }

    /// The first place in reading order from here on where a box of `size`
    /// keeps `gap` from every box of `taken` (sorted by their top edge), and
    /// the row behind it. With `inside` the place lies in `area`, `None` when
    /// there is none; else the rows go on below it, and a box wider than the
    /// area may start at its left edge.
    fn next(
        mut self,
        size: kurbo::Size,
        taken: &[Rect],
        area: Rect,
        gap: f64,
        inside: bool,
    ) -> Option<(Point, Self)> {
        if inside && size.width > area.width() + GAP_EPS {
            return None;
        }
        // The taken boxes as high as the row: rows only go down, so a box
        // comes in once and leaves once.
        let mut near: Vec<Rect> = Vec::new();
        let mut later = taken.iter().peekable();
        loop {
            if inside && self.y + size.height > area.y1 + GAP_EPS {
                return None;
            }
            let ends_below = |t: &Rect| t.y1 + gap > self.y + GAP_EPS;
            near.retain(ends_below);
            let reached = self.y + size.height + gap - GAP_EPS;
            while let Some(t) = later.next_if(|t| t.y0 < reached) {
                if ends_below(t) {
                    near.push(*t);
                }
            }
            while self.x <= area.x0 || self.x + size.width <= area.x1 + GAP_EPS {
                let touched = near.iter().filter(|t| {
                    t.x0 - gap < self.x + size.width - GAP_EPS && self.x < t.x1 + gap - GAP_EPS
                });
                let Some(end) = touched.map(|t| t.x1).reduce(f64::max) else {
                    let at = Point::new(self.x, self.y);
                    self.x += size.width + gap;
                    self.height = self.height.max(size.height);
                    self.filled = true;
                    return Some((at, self));
                };
                self.x = end + gap;
            }
            // A row that taken boxes fill ends where the first of them does.
            let y = if self.filled {
                self.y + self.height + gap
            } else {
                near.iter().map(|t| t.y1 + gap).reduce(f64::min)?
            };
            self = Self {
                y,
                ..Self::top(area)
            };
        }
    }
}

/// The top-left corners of boxes of `sizes` laid out in reading order from
/// the top left of `area`, `gap` apart and `gap` from every box in `taken`:
/// a place that comes nearer is skipped, and a new row begins when the next
/// box would pass the right edge.
///
/// With nothing in `taken` the rows go on below the area when it has no room
/// for them, and a box wider than the area has a row to itself. Else a box
/// the rows have no room for takes the first free place of the whole area,
/// and only when there is none the rows go on below, clear of what is there.
pub fn side_by_side(sizes: &[kurbo::Size], taken: &[Rect], area: Rect, gap: f64) -> Vec<Point> {
    let mut boxes = taken.to_vec();
    boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    // The sizes with no free place: a larger box needs no look.
    let mut no_room: Vec<kurbo::Size> = Vec::new();
    let mut row = Row::top(area);
    let mut out = Vec::with_capacity(sizes.len());
    for &size in sizes {
        let hopeless = taken.is_empty()
            || (no_room.iter()).any(|n| n.width <= size.width && n.height <= size.height);
        let next = |from: Row, inside| from.next(size, &boxes, area, gap, inside);
        let mut found = None;
        if !hopeless {
            found = next(row, true)
                // A gap the rows left behind: they go on where they are.
                .or_else(|| next(Row::top(area), true).map(|(at, _)| (at, row)));
            if found.is_none() {
                no_room.push(size);
            }
        }
        let (at, after) = found
            .or_else(|| next(row, false))
            .expect("the rows go on below without an end");
        row = after;
        out.push(at);
        if !taken.is_empty() {
            let b = Rect::from_origin_size(at, size);
            boxes.insert(boxes.partition_point(|t| t.y0 <= b.y0), b);
        }
    }
    out
}

/// Whether the objects with boxes `boxes_of_ids` overlap one of `others`
/// or stick out of `area` (what makes the import card offer Place
/// beside). Touching is not overlapping.
pub fn needs_place_beside(boxes_of_ids: &[Rect], others: &[Rect], area: Rect) -> bool {
    let outside = |b: &Rect| {
        b.x0 < area.x0 - FIT_EPS
            || b.y0 < area.y0 - FIT_EPS
            || b.x1 > area.x1 + FIT_EPS
            || b.y1 > area.y1 + FIT_EPS
    };
    boxes_of_ids
        .iter()
        .any(|b| outside(b) || others.iter().any(|o| overlaps(*b, *o)))
}

/// What Place beside the design sees: the boxes of what moves, and every
/// box it keeps clear of. `object.place_beside`, `object.import` with
/// `place: "beside"` and the window's import card build it with
/// [`beside_boxes`], so they cannot differ.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Beside {
    /// The boxes of the objects that move (a whole Auto-arrange group by
    /// its frame).
    pub boxes: Vec<Rect>,
    /// Every other visible object's box, and the frame of every
    /// Auto-arrange group that arranges around other objects.
    pub taken: Vec<Rect>,
    /// What earlier cuts take on the sheets of what moves.
    pub earlier: Vec<Rect>,
    /// The distance to them, mm.
    pub earlier_mm: f64,
    /// As [`EarlierCuts::as_one`]: what moves and what stays lie together
    /// where no earlier cut is.
    pub as_one: bool,
}

impl Beside {
    /// The block that moves: the union of [`Beside::boxes`], `None` when
    /// nothing that moves has a box.
    pub fn block(&self) -> Option<Rect> {
        self.boxes.iter().copied().reduce(|a, b| a.union(b))
    }

    /// [`needs_place_beside`] of these boxes, or one is too near to an earlier
    /// cut.
    pub fn needed(&self, area: Rect) -> bool {
        let near = |b: &Rect| (self.earlier.iter()).any(|e| self.too_near(*b, *e));
        needs_place_beside(&self.boxes, &self.taken, area) || self.boxes.iter().any(near)
    }

    fn too_near(&self, b: Rect, earlier: Rect) -> bool {
        nearer(b, earlier, self.earlier_mm - GAP_EPS)
    }

    /// How far the block moves: nothing when it already lies inside `area`
    /// at least `gap` from every taken box and clear of every earlier cut, else to the [`nearest_free_spot`]
    /// to its top-left. `None` when there is no such spot; zero when
    /// nothing that moves has a box.
    pub fn shift(&self, area: Rect, gap: f64) -> Option<Vec2> {
        let Some(block) = self.block() else {
            return Some(Vec2::ZERO);
        };
        let clear = holds(area.inflate(FIT_EPS, FIT_EPS), block)
            && self.taken.iter().all(|t| {
                block.x0 >= t.x1 + gap - GAP_EPS
                    || block.x1 <= t.x0 - gap + GAP_EPS
                    || block.y0 >= t.y1 + gap - GAP_EPS
                    || block.y1 <= t.y0 - gap + GAP_EPS
            });
        let stays = self.taken.iter().copied().reduce(|a, b| a.union(b));
        let stays = stays.filter(|_| self.as_one);
        let own = stays.map_or(block, |s| s.union(block));
        if clear && !(self.earlier.iter()).any(|e| self.too_near(own, *e)) {
            return Some(Vec2::ZERO);
        }
        let (size, from) = (block.size().to_vec2(), block.origin());
        if self.as_one && !self.earlier.is_empty() {
            let rects = clear_rects(area, &self.earlier, self.earlier_mm).into_iter();
            let spots = rects
                .filter(|r| stays.is_none_or(|s| holds(r.inflate(FRAME_FIT_MM, FRAME_FIT_MM), s)))
                .filter_map(|r| nearest_free_spot(r, &self.taken, size, gap, from));
            let key = |p: &Point| (snapped((*p - from).hypot()), snapped(p.y), snapped(p.x));
            return spots.min_by_key(key).map(|p| p - from);
        }
        let mut taken = self.taken.clone();
        taken.extend(keep_off(&self.earlier, self.earlier_mm, gap));
        nearest_free_spot(area, &taken, size, gap, from).map(|p| p - from)
    }
}

/// One object as Place beside sees it: its id, whether it is visible, and
/// its Arrange once box (`arrange_bounds`), `None` without one.
pub type BesideObject = (flatcraft_core::document::ObjectId, bool, Option<Rect>);

/// [`Beside`] for the objects `moving` (leaves, with the linked outlines
/// that follow them) among `objects` (every leaf of the document).
///
/// What moves counts by its visible objects' boxes; an Auto-arrange group
/// whose objects all move counts by its frame instead. What stays counts
/// by every visible object's box (members of Auto-arrange groups
/// included), plus the frame of every Auto-arrange group with "arrange
/// around other objects" on: an object dropped on such a frame pushes the
/// members away, so the members alone would not show the overlap. A
/// group whose objects are all hidden takes no place.
pub fn beside_boxes(
    tree: &flatcraft_core::nodes::Tree,
    objects: &[BesideObject],
    moving: &[flatcraft_core::document::ObjectId],
) -> Beside {
    use flatcraft_core::document::ObjectId;
    use std::collections::BTreeSet;
    let moving: BTreeSet<ObjectId> = moving.iter().copied().collect();
    let shown: BTreeSet<ObjectId> = objects
        .iter()
        .filter(|(_, visible, _)| *visible)
        .map(|(id, _, _)| *id)
        .collect();
    let mut out = Beside::default();
    // The Auto-arrange groups whose objects all move.
    let mut whole = BTreeSet::new();
    for g in tree.groups() {
        let Some(a) = g.auto_arrange.as_ref() else {
            continue;
        };
        let leaves = tree.leaves_of(g.id);
        let any_shown = leaves.iter().any(|l| shown.contains(l));
        if !leaves.is_empty() && leaves.iter().all(|l| moving.contains(l)) {
            whole.insert(g.id);
            if any_shown {
                out.boxes.push(a.frame);
            }
        } else if a.around_others && any_shown {
            out.taken.push(a.frame);
        }
    }
    for (id, visible, b) in objects {
        let Some(b) = b.filter(|_| *visible) else {
            continue;
        };
        if !moving.contains(id) {
            out.taken.push(b);
        } else if tree.auto_of(*id).is_none_or(|g| !whole.contains(&g)) {
            out.boxes.push(b);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack_runs(items: &[PackItem<u32>], skip: bool) -> (Packing<u32>, u64) {
        SKIP_REPEATS.with(|c| c.set(skip));
        let before = PACK_ORDER_RUNS.with(std::cell::Cell::get);
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let p = pack(items, &[Rect::new(40.0, 40.0, 60.0, 60.0)], area, 2.0);
        SKIP_REPEATS.with(|c| c.set(true));
        (p, PACK_ORDER_RUNS.with(std::cell::Cell::get) - before)
    }

    fn items(sizes: &[(f64, f64)]) -> Vec<PackItem<u32>> {
        sizes
            .iter()
            .enumerate()
            .map(|(k, &(w, h))| PackItem {
                key: k as u32,
                bounds: Rect::new(0.0, 0.0, w, h),
                turned: Some(Vec2::new(h, w)),
            })
            .collect()
    }

    #[test]
    fn identical_items_pack_in_one_order() {
        let same = items(&[(10.0, 10.0); 50]);
        let (skipped, runs) = pack_runs(&same, true);
        assert_eq!(runs, 1);
        let (full, all_runs) = pack_runs(&same, false);
        assert_eq!(all_runs, 4);
        assert_eq!(skipped, full);
    }

    #[test]
    fn mixed_items_still_try_every_order() {
        // Tallest A C D B, Widest B D C A, Largest D C A B, Longest B A D C.
        let mixed = items(&[(4.0, 12.0), (14.0, 3.0), (8.0, 8.0), (11.0, 7.0)]);
        let (skipped, runs) = pack_runs(&mixed, true);
        assert_eq!(runs, 4);
        assert_eq!(skipped, pack_runs(&mixed, false).0);
        // Tallest and Largest sort these three alike (5x30, 10x10, 20x5).
        let three = items(&[(10.0, 10.0), (20.0, 5.0), (5.0, 30.0)]);
        let (skipped, runs) = pack_runs(&three, true);
        assert_eq!(runs, 3);
        assert_eq!(skipped, pack_runs(&three, false).0);
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-9
    }

    #[test]
    fn join_outlines_gives_the_sources_their_outlines_key() {
        use flatcraft_core::document::ObjectId;
        let id = ObjectId;
        // Leaves 1 (source of 3), 2 (source of 3 and 4), 3 and 4 (outlines)
        // and 5, with 2 in group 10.
        let order = [id(1), id(2), id(3), id(4), id(5)];
        let mut keys = vec![id(1), id(10), id(3), id(4), id(5)];
        let mut chosen = vec![id(1), id(10), id(5)];
        let links = [(id(3), vec![id(1), id(2)]), (id(4), vec![id(2)])];
        join_outlines(&mut keys, &mut chosen, &order, &links);
        assert_eq!(
            keys,
            vec![id(3); 4]
                .into_iter()
                .chain([id(5)])
                .collect::<Vec<_>>()
        );
        assert_eq!(chosen, vec![id(3), id(5)], "1 and 10 left: once by 3");
        // A chosen group with a source in it packs whole with the outline
        // outside it: 6 shares the group's key with source 2.
        let order3 = [id(1), id(2), id(6), id(3)];
        let mut keys3 = vec![id(1), id(10), id(10), id(3)];
        let mut chosen3 = vec![id(10)];
        join_outlines(&mut keys3, &mut chosen3, &order3, &[(id(3), vec![id(2)])]);
        assert_eq!(keys3, vec![id(1), id(3), id(3), id(3)]);
        assert_eq!(chosen3, vec![id(3)]);
        // Nothing linked: nothing changes.
        let mut keys2 = vec![id(1), id(10), id(3), id(4), id(5)];
        let mut chosen2 = vec![id(1), id(5)];
        join_outlines(&mut keys2, &mut chosen2, &order, &[]);
        assert_eq!(keys2, vec![id(1), id(10), id(3), id(4), id(5)]);
        assert_eq!(chosen2, vec![id(1), id(5)]);
    }

    #[test]
    fn four_over_a_full_turn_are_quarter_turns() {
        assert_eq!(circular_angles(4, 360.0), vec![90.0, 180.0, 270.0]);
        let c = circular_copies(Point::new(10.0, 0.0), Point::new(0.0, 0.0), 4, 360.0, true);
        let want = [
            (Point::new(0.0, 10.0), 90.0),
            (Point::new(-10.0, 0.0), 180.0),
            (Point::new(0.0, -10.0), 270.0),
        ];
        assert_eq!(c.len(), 3);
        for (t, (p, a)) in c.iter().zip(want) {
            assert!(close(t.center, p), "{t:?} vs {p:?}");
            assert_eq!(t.rotate_deg, a);
        }
    }

    #[test]
    fn three_over_a_half_turn_end_at_the_arc_end() {
        assert_eq!(circular_angles(3, 180.0), vec![90.0, 180.0]);
        let c = circular_copies(
            Point::new(60.0, 50.0),
            Point::new(50.0, 50.0),
            3,
            180.0,
            false,
        );
        assert!(close(c[0].center, Point::new(50.0, 60.0)), "{c:?}");
        assert!(close(c[1].center, Point::new(40.0, 50.0)), "{c:?}");
        assert!(c.iter().all(|t| t.rotate_deg == 0.0), "rotate copies off");
    }

    #[test]
    fn odd_angles_and_a_full_turn_backwards() {
        let a = circular_angles(6, 360.0);
        assert_eq!(a.len(), 5);
        assert!((a[0] - 60.0).abs() < 1e-12);
        assert_eq!(circular_angles(4, -360.0), vec![-90.0, -180.0, -270.0]);
        assert!(circular_angles(1, 360.0).is_empty());
    }

    #[test]
    fn rotated_centres_turn_about_the_mean_or_stay() {
        let c = [Point::new(0.0, 0.0), Point::new(10.0, 0.0)];
        let g = rotated_centres(&c, 90.0, false);
        assert!(close(g[0], Point::new(5.0, -5.0)), "{g:?}");
        assert!(close(g[1], Point::new(5.0, 5.0)), "{g:?}");
        assert_eq!(rotated_centres(&c, 90.0, true), c.to_vec());
        assert_eq!(rotated_centres(&c[..1], 90.0, false), vec![c[0]]);
    }

    #[test]
    fn grid_and_step_offsets() {
        let b = Rect::new(0.0, 0.0, 10.0, 20.0);
        let o = grid_offsets(b, Some(2), 3, 1.0, 2.0);
        assert_eq!(
            o,
            vec![
                Vec2::new(11.0, 0.0),
                Vec2::new(0.0, 22.0),
                Vec2::new(11.0, 22.0)
            ]
        );
        assert_eq!(grid_offsets(b, None, 2, 5.0, 0.0)[1], Vec2::new(30.0, 0.0));
        assert_eq!(
            step_offsets(Vec2::new(1.5, -2.0), 2),
            vec![Vec2::new(1.5, -2.0), Vec2::new(3.0, -4.0)]
        );
    }

    #[test]
    fn pattern_centre_is_the_box_centre() {
        let boxes = [
            Rect::new(0.0, 0.0, 10.0, 10.0),
            Rect::new(20.0, 0.0, 40.0, 30.0),
        ];
        assert_eq!(pattern_centre(&boxes), Some(Point::new(20.0, 15.0)));
        assert_eq!(pattern_centre(&[]), None);
    }

    fn clear_of(spot: Point, size: Vec2, taken: &[Rect], gap: f64) -> bool {
        let r = Rect::from_origin_size(spot, size.to_size());
        taken.iter().all(|t| {
            r.x0 >= t.x1 + gap - 1e-9
                || r.x1 <= t.x0 - gap + 1e-9
                || r.y0 >= t.y1 + gap - 1e-9
                || r.y1 <= t.y0 - gap + 1e-9
        })
    }

    #[test]
    fn an_empty_area_gives_its_top_left() {
        let area = Rect::new(5.0, 5.0, 300.0, 300.0);
        let size = Vec2::new(30.0, 30.0);
        assert_eq!(free_spot(area, &[], size, 5.0), Some(Point::new(5.0, 5.0)));
    }

    #[test]
    fn the_spot_keeps_the_gap_and_stays_inside() {
        let area = Rect::new(5.0, 5.0, 299.8, 299.8);
        let size = Vec2::new(30.0, 30.0);
        let taken = [
            Rect::new(0.0, 0.0, 100.0, 50.0),
            Rect::new(120.5, 3.0, 180.0, 20.0),
            Rect::new(200.0, 0.0, 299.8, 299.8),
        ];
        let spot = free_spot(area, &taken, size, 5.0).unwrap();
        assert!(clear_of(spot, size, &taken, 5.0), "{spot:?}");
        let r = Rect::from_origin_size(spot, size.to_size());
        assert!(r.x0 >= area.x0 && r.y0 >= area.y0 && r.x1 <= area.x1 && r.y1 <= area.y1);
        // Row by row from the top: between the first two boxes there is
        // room only from x 105 (gap after 100), and 105 + 30 + 5 > 120.5,
        // so the first row that fits is below the second box.
        assert_eq!(spot, Point::new(105.0, 25.0));
    }

    #[test]
    fn a_full_area_has_no_spot() {
        let area = Rect::new(5.0, 5.0, 299.8, 299.8);
        let size = Vec2::new(30.0, 30.0);
        assert_eq!(
            free_spot(area, &[Rect::new(20.0, 20.0, 280.0, 280.0)], size, 5.0),
            None
        );
        assert_eq!(
            free_spot(Rect::new(0.0, 0.0, 20.0, 20.0), &[], size, 5.0),
            None
        );
    }

    #[test]
    fn a_long_roll_is_searched_in_coarser_steps() {
        let area = Rect::new(5.0, 5.0, 299.8, 2995.0);
        let size = Vec2::new(30.0, 30.0);
        let taken = [Rect::new(0.0, 0.0, 300.0, 2000.0)];
        let spot = free_spot(area, &taken, size, 5.0).unwrap();
        assert!(clear_of(spot, size, &taken, 5.0), "{spot:?}");
        assert!(spot.y >= 2005.0 && spot.y < 2010.0, "{spot:?}");
    }

    #[test]
    fn a_gap_a_hair_short_still_counts() {
        let area = Rect::new(0.0, 0.0, 300.0, 300.0);
        let size = Vec2::new(30.0, 30.0);
        // Float noise: the box ends 1e-9 mm past 95, so x 100 is 5 mm
        // away less a hair.
        let taken = [Rect::new(0.0, 0.0, 95.000_000_001, 300.0)];
        assert_eq!(
            free_spot(area, &taken, size, 5.0),
            Some(Point::new(100.0, 0.0))
        );
        // A real overlap of 0.01 mm does not.
        let taken = [Rect::new(0.0, 0.0, 95.01, 300.0)];
        assert_eq!(
            free_spot(area, &taken, size, 5.0),
            Some(Point::new(101.0, 0.0))
        );
    }

    #[test]
    fn nearest_free_spot_prefers_the_spot_next_to_where_it_was() {
        let area = Rect::new(0.0, 0.0, 300.0, 300.0);
        let taken = [Rect::new(100.0, 100.0, 200.0, 200.0)];
        let size = Vec2::new(50.0, 50.0);
        // Left (45, 120) and above (120, 45) are both 75 away, right and
        // below are 85: the tie goes to the smaller y.
        let spot = nearest_free_spot(area, &taken, size, 5.0, Point::new(120.0, 120.0)).unwrap();
        assert!(close(spot, Point::new(120.0, 45.0)), "{spot:?}");
        assert!(clear_of(spot, size, &taken, 5.0), "{spot:?}");
    }

    /// Many boxes at places by chance: every file is clear of all others,
    /// and one lies outside only when there was no free place for it.
    #[test]
    fn side_by_side_leaves_no_free_place_unused() {
        let area = Rect::new(5.0, 5.0, 295.0, 295.0);
        let gap = 5.0;
        let mut seed = 7u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            ((seed >> 33) % n) as f64
        };
        let mut below = 0;
        for objects in [0, 1, 5, 30, 120] {
            for _ in 0..10 {
                let taken: Vec<Rect> = (0..objects)
                    .map(|_| {
                        let at = Point::new(next(320) - 10.0, next(320) - 10.0);
                        Rect::from_origin_size(at, (1.0 + next(25), 1.0 + next(25)))
                    })
                    .collect();
                let sizes: Vec<kurbo::Size> = (0..60)
                    .map(|_| kurbo::Size::new(3.0 + next(60), 3.0 + next(60)))
                    .collect();
                let places = side_by_side(&sizes, &taken, area, gap);
                let mut there = taken.clone();
                for (at, size) in places.iter().zip(&sizes) {
                    assert!(clear_of(*at, size.to_vec2(), &there, gap), "{at:?}");
                    let b = Rect::from_origin_size(*at, *size);
                    if !taken.is_empty() && !holds(area.inflate(1e-6, 1e-6), b) {
                        below += 1;
                        assert_eq!(free_spot(area, &there, size.to_vec2(), gap), None);
                    }
                    there.push(b);
                }
            }
        }
        assert!(below > 0, "some had to go below");
    }

    #[test]
    fn needs_place_beside_sees_overlap_and_outside() {
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let other = Rect::new(40.0, 40.0, 60.0, 60.0);
        let at = |x: f64, y: f64| Rect::new(x, y, x + 10.0, y + 10.0);
        // Clear of the other, inside the area.
        assert!(!needs_place_beside(&[at(10.0, 10.0)], &[other], area));
        // Touching is not overlap, and an edge on the area's edge is in.
        assert!(!needs_place_beside(&[at(30.0, 40.0)], &[other], area));
        assert!(!needs_place_beside(&[at(90.0, 0.0)], &[other], area));
        // Overlap, by one box of several.
        assert!(needs_place_beside(
            &[at(10.0, 10.0), at(35.0, 35.0)],
            &[other],
            area
        ));
        // Sticking out of the area, with nothing else on the mat.
        assert!(needs_place_beside(&[at(95.0, 10.0)], &[], area));
        assert!(needs_place_beside(&[at(-1.0, 10.0)], &[], area));
        // Nothing moves: nothing to offer.
        assert!(!needs_place_beside(&[], &[other], area));
    }

    #[test]
    fn beside_stays_when_clear_and_moves_to_the_nearest_spot_otherwise() {
        let area = Rect::new(0.0, 0.0, 300.0, 300.0);
        let taken = vec![Rect::new(100.0, 100.0, 200.0, 200.0)];
        let clear = Beside {
            boxes: vec![Rect::new(10.0, 10.0, 60.0, 60.0)],
            taken: taken.clone(),
            ..Default::default()
        };
        assert_eq!(clear.shift(area, 5.0), Some(Vec2::ZERO));
        let over = Beside {
            boxes: vec![
                Rect::new(120.0, 120.0, 140.0, 140.0),
                Rect::new(150.0, 150.0, 170.0, 170.0),
            ],
            taken,
            ..Default::default()
        };
        assert_eq!(over.block(), Some(Rect::new(120.0, 120.0, 170.0, 170.0)));
        let d = over.shift(area, 5.0).unwrap();
        assert!(close(
            (over.block().unwrap() + d).origin(),
            Point::new(120.0, 45.0)
        ));
        // No room at all.
        let small = Rect::new(0.0, 0.0, 40.0, 300.0);
        assert_eq!(over.shift(small, 5.0), None);
    }

    #[test]
    fn nearest_free_spot_is_none_without_room() {
        let area = Rect::new(0.0, 0.0, 100.0, 100.0);
        let size = Vec2::new(30.0, 30.0);
        let from = Point::new(10.0, 10.0);
        assert_eq!(
            nearest_free_spot(area, &[], Vec2::new(120.0, 10.0), 5.0, from),
            None
        );
        let taken = [Rect::new(20.0, 20.0, 80.0, 80.0)];
        assert_eq!(nearest_free_spot(area, &taken, size, 5.0, from), None);
    }

    /// Hundreds of earlier cuts are looked at once for each list, not once
    /// for each object or each order.
    #[test]
    fn earlier_cuts_are_taken_out_once() {
        let area = Rect::new(0.0, 0.0, 600.0, 600.0);
        let ghost = |i: u32| {
            let at = Point::new(f64::from(i % 20) * 30.0, f64::from(i / 20) * 15.0);
            Rect::from_origin_size(at, (4.0, 4.0))
        };
        let earlier = EarlierCuts {
            distance: 2.0,
            sheets: vec![(0..300).map(ghost).collect()],
            of: (0..200).map(|k| (k, 0)).collect(),
            ..Default::default()
        };
        let object = |k: u32| AutoObject {
            key: k,
            visible: true,
            bounds: Some(Rect::new(0.0, 0.0, 5.0 + f64::from(k % 7), 6.0)),
            may_turn: false,
            turned_bounds: None,
            frame: None,
        };
        let objects: Vec<_> = (0..200).map(object).collect();
        let before = OBSTACLES_TAKEN.with(std::cell::Cell::get);
        let plan = auto_arrange(&objects, &[], area, 5.0, false, &earlier);
        assert_eq!(plan.moves.len(), 200);
        // Its own list, and the one of items without a sheet.
        let taken = OBSTACLES_TAKEN.with(std::cell::Cell::get) - before;
        assert_eq!(taken, 600);
        for (k, d) in &plan.moves {
            let b = objects[*k as usize].bounds.unwrap() + *d;
            for g in &earlier.sheets[0] {
                assert!(!nearer(b, *g, 2.0 - 2.0 * FRAME_FIT_MM), "{b:?} {g:?}");
            }
        }
    }

    #[test]
    fn keep_off_never_gives_less_than_the_distance() {
        let boxes = [
            Rect::new(10.0, 10.0, 30.0, 30.0),
            Rect::new(10.0, 10.0, 11.0, 30.0),
            Rect::new(10.0, 10.0, 10.0, 30.0),
        ];
        for (distance, spacing) in [(5.0, 5.0), (12.0, 5.0), (1.0, 5.0), (0.0, 0.0)] {
            for (b, o) in boxes.iter().zip(keep_off(&boxes, distance, spacing)) {
                let left = b.x0 - (o.x0 - spacing);
                let right = o.x1 + spacing - b.x1;
                assert!(left >= distance && right >= distance, "{o:?}");
            }
            let wide = keep_off(&boxes[..1], distance, spacing)[0];
            assert_eq!(wide.x1 + spacing, 30.0 + distance);
        }
    }
}
