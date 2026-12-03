//! The data of shape edits: per-ring changes (move, scale, turn, hide) on
//! top of an object's base geometry, and the plain index of its rings and
//! shapes. Reading rings, nesting, applying and matching live in the
//! engine; this module only holds the data.

use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};

use crate::geometry::CutPath;

/// The affine that changes nothing, as kurbo's six coefficients.
pub const IDENTITY: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// Below this, an affine flattens a shape to a line or a point.
const MIN_DETERMINANT: f64 = 1e-12;

/// True if every coefficient is within `1e-9` of [`IDENTITY`].
pub fn is_identity(a: &[f64; 6]) -> bool {
    a.iter().zip(IDENTITY).all(|(v, i)| (v - i).abs() <= 1e-9)
}

/// Which ring of the base geometry an edit belongs to, found again after a
/// retrace or reload by kind, place and size. All in the object's local mm.
/// The numbers are read leniently, as [`ShapeEdit::affine`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct RingKey {
    pub hole: bool,
    pub closed: bool,
    /// The area centroid of a closed ring, the box centre of an open one.
    #[serde(default = "not_finite", deserialize_with = "lenient_numbers")]
    pub centre_mm: [f64; 2],
    /// The box width and height.
    #[serde(default = "not_finite", deserialize_with = "lenient_numbers")]
    pub size_mm: [f64; 2],
    /// The area in mm² of a closed ring, the length in mm of an open one.
    #[serde(default = "not_finite_one", deserialize_with = "lenient_number")]
    pub measure: f64,
}

impl RingKey {
    fn is_finite(&self) -> bool {
        self.centre_mm
            .iter()
            .chain(&self.size_mm)
            .chain([&self.measure])
            .all(|v| v.is_finite())
    }
}

/// The edit of one ring: an affine in the object's local mm (identity when
/// it is only hidden) and whether it is hidden.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeEdit {
    pub ring: RingKey,
    /// kurbo's six coefficients. Read leniently, so a damaged or missing
    /// number does not stop a project from opening: it reads as not finite
    /// and [`ShapeEdits::check`] drops the edit.
    #[serde(default = "not_finite", deserialize_with = "lenient_numbers")]
    pub affine: [f64; 6],
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl ShapeEdit {
    pub fn affine(&self) -> kurbo::Affine {
        kurbo::Affine::new(self.affine)
    }

    /// Why this edit cannot be used on its own, if it cannot: a number
    /// that is not finite, or an affine that flattens its shape.
    fn fault(&self) -> Option<&'static str> {
        if !self.affine.iter().all(|v| v.is_finite()) || !self.ring.is_finite() {
            Some("has a number that is not finite")
        } else if self.affine().determinant().abs() <= MIN_DETERMINANT {
            Some("flattens its shape")
        } else {
            None
        }
    }
}

/// The shape edits of one object. At most one edit per ring, and none that
/// is identity and shown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShapeEdits {
    pub edits: Vec<ShapeEdit>,
    #[serde(skip)]
    pub basis: Basis,
}

impl ShapeEdits {
    /// Ok if the edits are ones a project may hold: every number finite,
    /// every affine keeps an area, at most one edit per ring, and no edit
    /// that changes nothing.
    pub fn check(&self) -> Result<(), String> {
        for (n, e) in self.edits.iter().enumerate() {
            let n = n + 1;
            if let Some(why) = e.fault() {
                return Err(format!("shape edit {n} {why}"));
            }
            if is_identity(&e.affine) && !e.hidden {
                return Err(format!("shape edit {n} changes nothing"));
            }
            if self.edits[..n - 1].iter().any(|o| o.ring == e.ring) {
                return Err(format!("shape edit {n} is a second edit of one ring"));
            }
        }
        Ok(())
    }

    /// Cuts the edits down to the ones [`ShapeEdits::check`] accepts: an
    /// edit with a number that is not finite or an affine that flattens
    /// its shape, and a second edit of one ring, are dropped and counted;
    /// an edit that changes nothing is dropped without counting. Returns
    /// how many were dropped as unreadable.
    pub fn keep_usable(&mut self) -> usize {
        let mut unreadable = 0;
        let mut kept: Vec<ShapeEdit> = Vec::with_capacity(self.edits.len());
        for e in std::mem::take(&mut self.edits) {
            if e.fault().is_some() || kept.iter().any(|k| k.ring == e.ring) {
                unreadable += 1;
            } else if e.hidden || !is_identity(&e.affine) {
                kept.push(e);
            }
        }
        self.edits = kept;
        unreadable
    }

    /// True if both hold the same edits number for number, where a number
    /// that is not a number equals another such: two copies of one damaged
    /// file entry are the same edits.
    pub fn same_values(&self, other: &ShapeEdits) -> bool {
        fn same(a: &[f64], b: &[f64]) -> bool {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| x == y || (x.is_nan() && y.is_nan()))
        }
        let numbers = |e: &ShapeEdit| {
            let k = &e.ring;
            [
                k.centre_mm[0],
                k.centre_mm[1],
                k.size_mm[0],
                k.size_mm[1],
                k.measure,
            ]
        };
        self.edits.len() == other.edits.len()
            && self.edits.iter().zip(&other.edits).all(|(a, b)| {
                a.ring.hole == b.ring.hole
                    && a.ring.closed == b.ring.closed
                    && a.hidden == b.hidden
                    && same(&a.affine, &b.affine)
                    && same(&numbers(a), &numbers(b))
            })
    }

    /// How many edits hide their ring.
    pub fn hidden(&self) -> usize {
        self.edits.iter().filter(|e| e.hidden).count()
    }

    /// How many shown edits move, scale or turn their ring; a hidden one
    /// counts as hidden only.
    pub fn moved(&self) -> usize {
        self.edits
            .iter()
            .filter(|e| !e.hidden && !is_identity(&e.affine))
            .count()
    }
}

/// A number as a project file may hold it: a number, or a
/// damaged value that reads as not finite.
#[derive(Deserialize)]
#[serde(untagged)]
enum LenientNumber {
    Number(f64),
    Text(String),
    Other(serde::de::IgnoredAny),
}

impl LenientNumber {
    fn value(self) -> f64 {
        match self {
            LenientNumber::Number(v) => v,
            LenientNumber::Text(t) => match t.as_str() {
                "inf" => f64::INFINITY,
                "-inf" => f64::NEG_INFINITY,
                _ => f64::NAN,
            },
            LenientNumber::Other(_) => f64::NAN,
        }
    }
}

/// `N` numbers, or `NaN`s where the value is damaged: a string ("NaN",
/// "inf", "-inf", anything else reads as NaN), `null`, or a list of another
/// length.
fn lenient_numbers<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<[f64; N], D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum List {
        List(Vec<LenientNumber>),
        Other(serde::de::IgnoredAny),
    }
    let mut out = not_finite();
    if let List::List(numbers) = List::deserialize(d)?
        && numbers.len() == N
    {
        for (slot, n) in out.iter_mut().zip(numbers) {
            *slot = n.value();
        }
    }
    Ok(out)
}

/// One number, `NaN` where it is damaged (see [`lenient_numbers`]).
fn lenient_number<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(LenientNumber::deserialize(d)?.value())
}

/// What a missing list of numbers reads as.
fn not_finite<const N: usize>() -> [f64; N] {
    [f64::NAN; N]
}

/// What a missing number reads as.
fn not_finite_one() -> f64 {
    f64::NAN
}

/// A shape or one of its holes as agents name it: 1-based numbers, shapes
/// in base order, holes in their shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ShapeRef {
    pub shape: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole: Option<usize>,
}

/// One subpath of the base geometry.
#[derive(Debug, Clone)]
pub struct Ring {
    /// The path of the base geometry it is in.
    pub path: usize,
    /// Its subpath within that path.
    pub sub: usize,
    pub closed: bool,
    pub hole: bool,
    /// How many closed rings hold it. Readers use [`Ring::hole`] and
    /// [`Ring::parent`], never the parity of this: with overlapping rings
    /// the depth and the parent chain can disagree.
    pub depth: usize,
    /// The nearest closed ring that holds it: a hole's outer, an island's
    /// hole.
    pub parent: Option<usize>,
    /// The 0-based index into [`ShapeIndex::shapes`] of the shape it
    /// belongs to; for a hole, its outer's shape.
    pub shape: usize,
    pub key: RingKey,
    /// Flattened points, in local mm.
    pub flat: Vec<kurbo::Point>,
    pub bounds: kurbo::Rect,
}

/// One outer ring with its holes (ring indices).
#[derive(Debug, Clone)]
pub struct Shape {
    pub outer: usize,
    pub holes: Vec<usize>,
}

/// The rings and shapes of a base geometry, rings in base order.
#[derive(Debug, Clone, Default)]
pub struct ShapeIndex {
    pub rings: Vec<Ring>,
    pub shapes: Vec<Shape>,
}

impl ShapeIndex {
    /// The ring a reference names, `None` when it is out of range.
    pub fn ring_of(&self, r: ShapeRef) -> Option<usize> {
        let shape = self.shapes.get(r.shape.checked_sub(1)?)?;
        match r.hole {
            None => Some(shape.outer),
            Some(h) => shape.holes.get(h.checked_sub(1)?).copied(),
        }
    }

    /// The reference of a ring: `{shape}` for an outer ring or a line,
    /// `{shape, hole}` for a hole.
    pub fn ref_of(&self, ring: usize) -> ShapeRef {
        let r = &self.rings[ring];
        let hole = r.hole.then(|| {
            let at = self.shapes[r.shape].holes.iter().position(|&h| h == ring);
            debug_assert!(at.is_some(), "hole ring {ring} is not in its shape's holes");
            at.map_or(0, |p| p + 1)
        });
        ShapeRef {
            shape: r.shape + 1,
            hole,
        }
    }

    /// The rings that hold `ring`, outermost first.
    pub fn holders(&self, ring: usize) -> Vec<usize> {
        let mut chain = Vec::new();
        let mut at = self.rings[ring].parent;
        while let Some(p) = at {
            chain.push(p);
            at = self.rings[p].parent;
        }
        chain.reverse();
        chain
    }

    /// Every ring `ring` holds, however deep, in base order.
    pub fn descendants(&self, ring: usize) -> Vec<usize> {
        (0..self.rings.len())
            .filter(|&r| {
                let mut at = self.rings[r].parent;
                while let Some(p) = at {
                    if p == ring {
                        return true;
                    }
                    at = self.rings[p].parent;
                }
                false
            })
            .collect()
    }

    /// The box of every ring, `None` when there is none.
    pub fn bounds(&self) -> Option<kurbo::Rect> {
        self.rings
            .iter()
            .map(|r| r.bounds)
            .reduce(|a, b| a.union(b))
    }
}

/// What the edited geometry was last built from, so a change can be told
/// from none. Never saved and never part of a comparison.
#[derive(Debug, Clone, Default)]
pub struct Basis(pub Option<Built>);

impl PartialEq for Basis {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The inputs and results of the last build.
#[derive(Debug, Clone)]
pub struct Built {
    /// The base geometry: the import or trace before edits.
    pub base: Arc<Vec<CutPath>>,
    pub index: Arc<ShapeIndex>,
    /// The edits it was built with.
    pub edits: Vec<ShapeEdit>,
    /// The edited geometry it wrote into the object.
    pub written: Arc<Vec<CutPath>>,
    /// `ring_map[p][s]` is the base ring of subpath `s` of path `p` of
    /// `written`.
    pub ring_map: Arc<Vec<Vec<usize>>>,
    /// The hidden rings at their placed spot in local mm, for drawing
    /// inside the object.
    pub hidden: Arc<Vec<CutPath>>,
    /// The shapes whose lines cross after the edits.
    pub crossing: Vec<ShapeRef>,
}
