//! Where the strokes of handwriting go: on its page, and the page on the
//! mat. Only numbers, no document.

use flatcraft_core::text::Align;
use flatcraft_core::transform::Transform;
use kurbo::{Affine, Point, Rect, Vec2};

use super::{Fit, LINE_PITCH, Strokes};

/// The shortest side of a page made around the ink, mm: a lone "-" has no
/// height, but its object needs one.
const MIN_PAGE_MM: f64 = 1.0;

/// How long a stroke of a single point is drawn, in letter heights.
const DOT: f64 = 0.05;

/// Points closer than this repeat each other, in letter heights. The file
/// keeps 6 decimals, where they could become one point.
const SAME: f64 = 1e-4;

/// Lines placed on a page, in mm of that page.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    /// The height of a capital letter, mm.
    pub size_mm: f64,
    /// The page, its corner at 0,0.
    pub page: Rect,
    /// The starting point: on the first baseline, at the side Align names.
    pub baseline: [f64; 2],
    /// The strokes of each line.
    pub lines: Vec<Vec<Vec<[f64; 2]>>>,
}

impl Placed {
    /// The box of the strokes, `Rect::ZERO` without any. These are the
    /// local bounds of the object, so [`on_mat`]'s transform places the
    /// page with `transform.affine(placed.ink())`.
    pub fn ink(&self) -> Rect {
        ink_box(self.lines.iter().flatten()).unwrap_or(Rect::ZERO)
    }
}

/// The box of the points of `strokes`.
fn ink_box<'a>(strokes: impl Iterator<Item = &'a Vec<[f64; 2]>>) -> Option<Rect> {
    strokes
        .flatten()
        .map(|p| Rect::new(p[0], p[1], p[0], p[1]))
        .reduce(|a, b| a.union(b))
}

/// `stroke` without points that repeat. A single point becomes a short
/// line, so every stroke stays a path; `None` for no point at all.
fn pen_stroke(stroke: &[[f64; 2]]) -> Option<Vec<[f64; 2]>> {
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(stroke.len());
    for p in stroke {
        let repeats = out
            .last()
            .is_some_and(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < SAME);
        if !repeats {
            out.push(*p);
        }
    }
    if let [p] = out[..] {
        out.push([p[0] + DOT, p[1]]);
    }
    (!out.is_empty()).then_some(out)
}

/// Places `lines` below each other, lined up by `align`, in the size `fit`
/// gives. A line without strokes but with a width (see
/// [`estimate`](super::estimate)) takes the room of capital letters.
pub fn place(lines: &[Strokes], line_spacing: f64, align: Align, fit: Fit) -> Placed {
    // First at size 1 with the starting point at 0,0.
    let mut ink: Option<Rect> = None;
    let mut placed: Vec<Vec<Vec<[f64; 2]>>> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let mut strokes: Vec<_> = line.paths.iter().filter_map(|s| pen_stroke(s)).collect();
        let room = ink_box(strokes.iter())
            .or_else(|| (line.width > 0.0).then(|| Rect::new(0.0, -1.0, line.width, 0.0)));
        if let Some(b) = room {
            let by = Vec2::new(
                match align {
                    Align::Left => -b.x0,
                    Align::Centre => -b.center().x,
                    Align::Right => -b.x1,
                },
                i as f64 * LINE_PITCH * line_spacing,
            );
            for p in strokes.iter_mut().flatten() {
                *p = [p[0] + by.x, p[1] + by.y];
            }
            let b = b + by;
            ink = Some(ink.map_or(b, |all| all.union(b)));
        }
        placed.push(strokes);
    }
    let ink = ink.unwrap_or(Rect::ZERO);

    let size_mm = match fit {
        Fit::Size(size) => size,
        Fit::Box { width, height } => {
            // A side without ink gives no limit.
            let size = (width / ink.width()).min(height / ink.height());
            if size.is_finite() { size } else { height }
        }
    };
    let ink = Rect::new(
        ink.x0 * size_mm,
        ink.y0 * size_mm,
        ink.x1 * size_mm,
        ink.y1 * size_mm,
    );
    // The page and where its corner is, seen from the starting point.
    let (width, height, x) = match fit {
        Fit::Size(_) => {
            let width = ink.width().max(MIN_PAGE_MM);
            let height = ink.height().max(MIN_PAGE_MM);
            (width, height, ink.center().x - width / 2.0)
        }
        Fit::Box { width, height } => {
            let x = match align {
                Align::Left => ink.x0,
                Align::Centre => ink.center().x - width / 2.0,
                Align::Right => ink.x1 - width,
            };
            (width, height, x)
        }
    };
    let y = ink.center().y - height / 2.0;
    for p in placed.iter_mut().flatten().flatten() {
        *p = [p[0] * size_mm - x, p[1] * size_mm - y];
    }
    Placed {
        size_mm,
        page: Rect::new(0.0, 0.0, width, height),
        baseline: [-x, -y],
        lines: placed,
    }
}

/// Where an object is before its handwriting is placed (again).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    pub transform: Transform,
    pub local_bounds: Rect,
    /// The page in local mm.
    pub frame: Rect,
    /// The starting point in local mm.
    pub baseline: Option<[f64; 2]>,
    /// The starting point on the mat of a new object.
    pub at: Option<[f64; 2]>,
}

/// The transform that puts `placed` on the mat in place of what `o` holds
/// now. A new object gets its starting point at `o.at`. Else the page
/// centre stays with [`Fit::Box`] and the starting point with
/// [`Fit::Size`]. The scale becomes 1, rotation and mirror stay. It
/// belongs to the local bounds [`Placed::ink`].
pub fn on_mat(o: Seat, placed: &Placed, fit: &Fit) -> Transform {
    let old = o.transform.affine(o.local_bounds);
    let start = Point::new(placed.baseline[0], placed.baseline[1]);
    let (local, target) = match (o.at, o.baseline, fit) {
        (Some([x, y]), _, _) => (start, Point::new(x, y)),
        (None, Some([x, y]), Fit::Size(_)) => (start, old * Point::new(x, y)),
        _ => (placed.page.center(), old * o.frame.center()),
    };
    let new = Transform {
        center_mm: Point::ZERO,
        scale_x: 1.0,
        scale_y: 1.0,
        ..o.transform
    };
    let turned: Affine = new.affine(placed.ink());
    Transform {
        center_mm: target - (turned * local).to_vec2(),
        ..new
    }
}
