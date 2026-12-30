//! Packs pieces by their real outlines instead of by their boxes.
//!
//! The method: every piece goes to the first free place from the top left
//! on a grid of cells, then it is pushed up and left until it touches. The
//! cells (`cells`) only find candidates. The exact distance between the
//! outlines (`near`) has the final word on every place. Several orders of
//! the pieces are packed and the best run is kept.
//!
//! What the lines of one piece enclose counts as filled, whichever loops
//! they belong to, so nothing is put into the hole of a ring. A bay with an
//! open mouth is free. The cells see to that too: a mouth narrower than a
//! cell is shut, and one narrower than two may be.
//!
//! The same input gives the same places on every computer: effort is
//! limited by counted [`Work`], never by time, and the places come from
//! `+ - * /` and square roots alone.

use kurbo::{Point, Rect, Vec2};

mod cells;
mod near;
mod run;
mod simple;
mod work;

pub use run::pack_shapes;
pub use simple::THIN_MM;

/// The outline of a piece as it lies on the mat, already flattened: its
/// loops, each with its points and whether it is closed. A loop of one
/// point is a dot.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outline {
    pub loops: Vec<(Vec<Point>, bool)>,
}

impl Outline {
    /// The box around all points, `None` without points or when one is not
    /// a finite number.
    pub fn bounds(&self) -> Option<Rect> {
        let mut points = self.loops.iter().flat_map(|(l, _)| l);
        let first = *points.next()?;
        let b = points.fold(Rect::from_points(first, first), |b, p| b.union_pt(*p));
        let finite = |(l, _): &(Vec<Point>, bool)| l.iter().all(|p| p.is_finite());
        (self.loops.iter().all(finite) && b.is_finite()).then_some(b)
    }
}

/// A turn about the centre of an item's box, clockwise on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Quarter {
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Quarter {
    /// Every turn, in the order ties are settled.
    pub const ALL: [Quarter; 4] = [
        Quarter::Deg0,
        Quarter::Deg90,
        Quarter::Deg180,
        Quarter::Deg270,
    ];

    /// Degrees clockwise, as [`crate::placement::rotate_about`] takes them.
    pub fn degrees(self) -> f64 {
        match self {
            Quarter::Deg0 => 0.0,
            Quarter::Deg90 => 90.0,
            Quarter::Deg180 => 180.0,
            Quarter::Deg270 => 270.0,
        }
    }
}

/// One piece to pack and the turns it may take. Without any turn in the
/// list it cannot be placed.
#[derive(Debug, Clone, Copy)]
pub struct ShapeItem<'a, K> {
    pub key: K,
    pub outline: &'a Outline,
    /// The exact box of the piece as it lies on the mat, the one
    /// [`crate::placement::pack`] gets. It decides about the edge of the
    /// area, and the piece turns about its centre. The flattened outline
    /// may stand out of it by the error.
    pub bounds: Rect,
    pub turns: &'a [Quarter],
}

/// Something that stays where it is, with the distance pieces keep to it.
#[derive(Debug, Clone, Copy)]
pub struct Obstacle<'a> {
    pub outline: &'a Outline,
    pub distance_mm: f64,
}

/// The distance between two pieces, and how far a flattened outline may be
/// off the real line. The packer adds the error of both outlines to every
/// distance. At the edge of the area the exact boxes count, without it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacing {
    pub mm: f64,
    pub tolerance_mm: f64,
}

/// How much [`pack_shapes`] may do, and did: a count of looks, never a
/// time. One look compares or writes one word of 64 cells. The rest is
/// counted as so many looks as take about as long: a pair of boxes 2, a
/// pair of segments 4, a segment on one row of cells 8, preparing a point
/// 32. The same input always takes the same number of looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Work(pub u64);

/// Where one piece goes: first `turn` about the centre of its box,
/// then the move by `delta`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlacedShape<K> {
    pub key: K,
    pub turn: Quarter,
    pub delta: Vec2,
}

/// The result of [`pack_shapes`].
#[derive(Debug, Clone, PartialEq)]
pub struct ShapePacking<K> {
    pub placed: Vec<PlacedShape<K>>,
    pub did_not_fit: Vec<K>,
    /// The extent of the placed boxes, without any distance (`area.y0`
    /// and `area.x0` when nothing is placed).
    pub bottom: f64,
    pub right: f64,
    /// Where the area has to end at least, so that these pieces still go to the
    /// same places: a little below `bottom`, as they are looked for on cells
    /// and then pushed up.
    pub needs: f64,
    /// What was used of the work, a pass that did not end counted too. Then
    /// it is a little more than the limit.
    pub work_done: Work,
    /// How many whole passes were done. With 0 the work was not enough for
    /// even one: nothing is placed, and `did_not_fit` tells nothing.
    pub passes: usize,
    /// The work ended before all the passes were done.
    pub ran_out: bool,
}
