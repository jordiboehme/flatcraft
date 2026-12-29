//! An Auto-arrange group by shape: its units go by their real outlines, as in
//! Arrange once ([`crate::by_shape`]), and the result by boxes stays the
//! measure.
//!
//! A settled group has to stay as it is when it arranges again. So everything
//! that is packed is seen from the corner of the frame, with every unit at its
//! own angle, on a grid of [`GRID_MM`]: where the group lies and how it is
//! turned right now makes no difference to the last bit.

use std::borrow::Cow;
use std::collections::BTreeMap;

use flatcraft_core::auto_arrange::{AutoArrange, Fit, WhyBoxes};
use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::nodes::Tree;
use kurbo::{Point, Rect, Vec2};

use super::layout::{self, Member, Place};
use super::pass::{self, GroupArranged, Unit};
use crate::by_shape::{Better, ByShape, Outlines, Shaped, better_of_both, shapes_of};
use crate::commands::arrange::{tidy_angles, turn_unit, turned_arrange_bounds};
use crate::commands::{arrange_bounds, inside};
use crate::cutgeom::{Knife, Traced, cut_outline};
use crate::earlier::around::Around;
use crate::mirror::MirrorFacts;
use crate::placement::{AutoObject, PackItem, auto_units};
use crate::session::Session;
use crate::shape_pack::{Obstacle, Outline, Spacing, Work};

/// How much one arrange of a group may do: well below a second.
pub const GROUP: Work = Work(40_000_000);

/// What is packed lies on this grid, mm.
const GRID_MM: f64 = 1e-6;

/// How much nearer than asked for a piece may already lie to stay, mm: the
/// rounding to the grid, and float noise.
const LIES_WELL_MM: f64 = 1e-5;

/// What arranging by shape needs beside the design.
#[derive(Debug, Clone, Default)]
pub struct Shaping {
    outlines: Outlines,
    /// How the job is mirrored; `None` when no group arranges by shape.
    facts: Option<MirrorFacts>,
}

impl Shaping {
    /// For the groups of `doc`, a design of `s`.
    pub fn of(s: &Session, doc: &Document) -> Self {
        let any = |g: &flatcraft_core::nodes::GroupNode| {
            g.auto_arrange.as_ref().is_some_and(AutoArrange::by_shape)
        };
        Self {
            outlines: s.outlines.clone(),
            facts: (doc.groups.iter().any(any)).then(|| MirrorFacts::from_session(doc, s)),
        }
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
    pub(super) fn near(&self, doc: &Document, knife: Knife, earlier: &Around) -> usize {
        self.facts.as_ref().map_or(0, |facts| {
            let found = earlier.found(doc, facts, knife);
            found.too_near.len() + found.weeding.len()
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
    fn pack(&self) -> Better<usize> {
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
            work: GROUP,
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
    /// their distances. Two that do so by their boxes are fine too.
    fn lies_well(&self, at: &[(f64, Vec2)]) -> bool {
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
            own.1.keeps_apart(o, (gap - LIES_WELL_MM).max(0.0))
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

/// Arranges the units of `g` by shape into the frame of `a`. Nothing changes in
/// `doc`.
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
    let turn_now = |u: &Unit| pass::turn_of(u, a);
    let own = at_own_angle(doc, units, turn_now, knife);
    let shown: Vec<(&Unit, Member<ObjectId>)> = (units.iter())
        .filter_map(|u| Some((u, pass::member(&own, u, false, knife)?)))
        .collect();
    let members: Vec<Member<ObjectId>> = shown.iter().map(|(_, m)| *m).collect();
    let mut boxes = pass::obstacles_in(doc, tree, g, knife, Some(pass::zone(a)));
    boxes.extend(earlier.of_group(doc, tree, g));
    let by_boxes = layout::arrange(a, &members, &boxes);

    let input = input(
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
    let better = with.outlines.packed(&input, || input.pack());
    let mut fitted = Fitted {
        used: Fit::Boxes,
        why_boxes: better.why_boxes.or(Some(WhyBoxes::NotBetter)),
        kept: false,
        shorter_mm: 0.0,
        more: 0,
    };
    let mut arranged = by_boxes.clone();
    let left = better.did_not_fit.len();
    if better.fit_used == Fit::Shapes && left <= by_boxes.overflow.len() {
        fitted = Fitted {
            used: Fit::Shapes,
            why_boxes: None,
            kept: false,
            shorter_mm: better.shorter_mm,
            more: by_boxes.overflow.len() - left,
        };
        arranged = placed(&input, &better, &members, a);
    }
    // What lies well is never thrown out of the frame.
    if !arranged.overflow.is_empty()
        && let Some(there) = as_they_lie(doc, &input, &shown, a, knife)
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

/// The units where they lie now, when all of them lie well in the frame.
fn as_they_lie(
    doc: &Document,
    input: &Input,
    shown: &[(&Unit, Member<ObjectId>)],
    a: &AutoArrange,
    knife: Knife,
) -> Option<GroupArranged> {
    let mut arranged = pass::nothing();
    let mut at = Vec::with_capacity(shown.len());
    for ((u, m), item) in shown.iter().zip(&input.items) {
        if u.children.iter().any(|c| a.overflow.contains(c)) {
            return None;
        }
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
    input.lies_well(&at).then_some(arranged)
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
