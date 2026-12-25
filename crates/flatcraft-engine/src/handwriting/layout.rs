//! Where the strokes of handwriting go: on its page, and the page on the
//! mat. Only numbers, no document.

use flatcraft_core::text::Align;
use flatcraft_core::transform::Transform;
use kurbo::{Point, Rect, Vec2};

use super::{LINE_PITCH, Strokes};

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
    /// The box of the strokes, `Rect::ZERO` without any. The local bounds of
    /// the object are the same but for the last decimals.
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

/// Places `lines` below each other, lined up by `align`, with capital
/// letters `size_mm` high. The page is the box of the ink. Where a line lies
/// from the starting point does not depend on the other lines.
pub fn place(lines: &[Strokes], line_spacing: f64, align: Align, size_mm: f64) -> Placed {
    // First at size 1 with the starting point at 0,0.
    let mut ink: Option<Rect> = None;
    let mut placed: Vec<Vec<Vec<[f64; 2]>>> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let mut strokes: Vec<_> = line.paths.iter().filter_map(|s| pen_stroke(s)).collect();
        if let Some(b) = ink_box(strokes.iter()) {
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
    let ink = Rect::new(
        ink.x0 * size_mm,
        ink.y0 * size_mm,
        ink.x1 * size_mm,
        ink.y1 * size_mm,
    );
    // The page and where its corner is, seen from the starting point.
    let width = ink.width().max(MIN_PAGE_MM);
    let height = ink.height().max(MIN_PAGE_MM);
    let x = ink.center().x - width / 2.0;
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

/// Where a handwriting stays when it is placed (again).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seat {
    /// Its rotation and mirror stay.
    pub transform: Transform,
    /// The starting point on the mat, mm.
    pub start: Point,
}

/// The transform that puts strokes with the box `ink` on the mat, their
/// starting point `baseline` at that of `seat`. The scale becomes 1,
/// rotation and mirror stay. It belongs to the local bounds `ink`.
pub fn on_mat(seat: Seat, baseline: [f64; 2], ink: Rect) -> Transform {
    let new = Transform {
        center_mm: Point::ZERO,
        scale_x: 1.0,
        scale_y: 1.0,
        ..seat.transform
    };
    let [x, y] = baseline;
    let start = new.affine(ink) * Point::new(x, y);
    Transform {
        center_mm: seat.start - start.to_vec2(),
        ..new
    }
}
