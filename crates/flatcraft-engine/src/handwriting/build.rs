//! Handwriting into an object and out of it again.

use std::sync::Arc;

use flatcraft_core::document::{CutMode, Document, Object, ObjectId, Source, StrokeMode};
use flatcraft_core::geometry::bounds;
use flatcraft_core::handwriting::Handwriting;
use flatcraft_core::text::auto_name;
use flatcraft_core::transform::Transform;
use kurbo::{BezPath, PathEl, Point, Rect};

use super::{LINE_PITCH, Placed, SOURCE_NAME, Seat, Strokes, on_mat};
use crate::offset::num;
use crate::text::{SVG_END, svg_header};

/// Strokes that do not come back from their own source (never expected).
const UNREADABLE: &str = "the strokes of the handwriting could not be read back";

impl Seat {
    /// The seat of `o`. An object without handwriting is a new one: its
    /// local 0,0 is the starting point.
    pub fn of(o: &Object) -> Self {
        let [x, y] = o.handwriting.as_ref().map_or([0.0, 0.0], |h| h.baseline);
        Self {
            transform: o.transform,
            start: o.transform.affine(o.local_bounds) * Point::new(x, y),
        }
    }
}

/// The height of a capital letter of `h` placed with `transform`, in mm and
/// not rounded: with it lines that are kept do not change at all.
pub fn letter_mm(h: &Handwriting, transform: &Transform) -> f64 {
    h.size_mm * transform.scale_y.abs()
}

/// The size a person sees: [`letter_mm`] of `o`, rounded to 0.1 mm and at
/// least that; 0.1 for an object without handwriting.
pub fn size_now(o: &Object) -> f64 {
    let size = o.handwriting.as_ref().map(|h| size_of(h, &o.transform));
    size.unwrap_or(0.1)
}

/// [`size_now`] of the handwriting `h` placed with `transform`.
pub fn size_of(h: &Handwriting, transform: &Transform) -> f64 {
    let tenths = (letter_mm(h, transform) * 10.0).round();
    tenths.max(1.0) / 10.0
}

/// The lines of `o` as they were written, taken back from its geometry.
/// `None` when it is no handwriting or its paths are not the strokes its
/// lines count: then nothing says which path belongs to which line.
pub fn strokes_of(o: &Object) -> Option<Vec<Strokes>> {
    let h = o.handwriting.as_ref()?;
    // The counts come from a file and may be anything.
    let count = h
        .lines
        .iter()
        .try_fold(0usize, |sum, l| sum.checked_add(l.strokes))?;
    if count != o.geometry.len() {
        return None;
    }
    let mut rest = o.geometry.iter();
    let mut out = Vec::with_capacity(h.lines.len());
    for (i, line) in h.lines.iter().enumerate() {
        let baseline = h.baseline[1] + i as f64 * LINE_PITCH * h.line_spacing * h.size_mm;
        let mut paths = Vec::with_capacity(line.strokes);
        for cut in rest.by_ref().take(line.strokes) {
            let mut stroke = open_line(&cut.path)?;
            for p in &mut stroke {
                *p = [p[0] / h.size_mm, (p[1] - baseline) / h.size_mm];
            }
            paths.push(stroke);
        }
        let xs = paths.iter().flatten().map(|p| p[0]);
        let left = xs.reduce(f64::min).unwrap_or(0.0);
        for p in paths.iter_mut().flatten() {
            p[0] -= left;
        }
        out.push(Strokes {
            paths: Arc::new(paths),
            hard_to_read: line.hard_to_read,
        });
    }
    Some(out)
}

/// The points of one open line; `None` for any other path.
fn open_line(path: &BezPath) -> Option<Vec<[f64; 2]>> {
    let mut points = Vec::with_capacity(path.elements().len());
    for (i, el) in path.elements().iter().enumerate() {
        match el {
            PathEl::MoveTo(p) if i == 0 => points.push([p.x, p.y]),
            PathEl::LineTo(p) if i > 0 => points.push([p.x, p.y]),
            _ => return None,
        }
    }
    (points.len() > 1).then_some(points)
}

/// The source of `placed`: one open path for each stroke, also for one
/// that ends where it starts.
fn svg(placed: &Placed) -> String {
    let mut svg = svg_header(placed.page);
    for stroke in placed.lines.iter().flatten() {
        svg.push_str(r#"<path d=""#);
        for (k, p) in stroke.iter().enumerate() {
            svg.push_str(if k == 0 { "M" } else { "L" });
            svg.push_str(&num(p[0]));
            svg.push(' ');
            svg.push_str(&num(p[1]));
        }
        svg.push_str(r#""/>"#);
    }
    svg.push_str(SVG_END);
    svg
}

/// Gives `o` the name `new` while it still has the one its words `old`
/// gave it. A new object takes it always.
fn follow_name(o: &mut Object, old: Option<&str>, new: &str) {
    if old.is_none_or(|old| o.name == old) {
        o.name = new.into();
    }
}

/// The name the words give an object: their first line that is not blank.
pub(super) fn name_of(h: &Handwriting) -> String {
    let mut words = h.lines.iter().map(|l| l.words.trim());
    auto_name(words.find(|w| !w.is_empty()).unwrap_or(""))
}

/// Makes `o` the handwriting `h` with the strokes `placed`: its source,
/// geometry, page, cut options, name and place ([`on_mat`]). The size, the
/// starting point and the number of strokes of each line in `h` are taken
/// from `placed`. Its linked copies are not touched: [`set`] does that.
fn set_one(o: &mut Object, mut h: Handwriting, placed: &Placed) -> Result<(), String> {
    if h.lines.len() != placed.lines.len() {
        return Err(format!(
            "the handwriting has {} lines of words and {} lines of strokes",
            h.lines.len(),
            placed.lines.len()
        ));
    }
    h.size_mm = placed.size_mm;
    h.baseline = placed.baseline;
    for (line, strokes) in h.lines.iter_mut().zip(&placed.lines) {
        line.strokes = strokes.len();
    }
    h.check()
        .map_err(|why| format!("the handwriting '{}' {why}", o.name))?;
    let mut points = placed.lines.iter().flatten().flatten().flatten();
    if !points.all(|v| v.is_finite()) {
        return Err(UNREADABLE.into());
    }
    let bytes: Arc<[u8]> = Arc::from(svg(placed).into_bytes());
    let source = Source::Svg {
        name: SOURCE_NAME.into(),
        bytes: bytes.clone(),
    };
    // Read as an open reads it, so an open gives the same.
    let read = crate::commands::sources::rebuild(&source, &bytes, 0.0)
        .map_err(|e| format!("{UNREADABLE}: {e}"))?;
    if read.paths.len() != placed.lines.iter().map(Vec::len).sum::<usize>() {
        return Err(UNREADABLE.into());
    }

    let old = o.handwriting.as_ref().map(name_of);
    follow_name(o, old.as_deref(), &name_of(&h));
    o.source = source;
    // With the bounds as they were read: those of `placed` differ in the
    // last decimals, and the starting point would wander with each write.
    let ink = bounds(&read.paths).unwrap_or(Rect::ZERO);
    o.transform = on_mat(Seat::of(o), placed.baseline, ink);
    o.local_bounds = ink;
    o.geometry = read.paths;
    o.frame = read.frame;
    o.cut.mode = CutMode::AllLines;
    o.cut.strokes = StrokeMode::CentreLine;
    o.cut.auto_threshold_mm = None;
    o.handwriting = Some(h);
    Ok(())
}

/// Makes the object `id` and its linked copies the handwriting `h` with the
/// strokes `placed`: all share them, and each keeps its own starting point,
/// rotation and mirror ([`on_mat`]). An object without handwriting is a new
/// one: its local 0,0 is the starting point. `hard_to_read` and `model` of
/// each line are taken from `h` as they are.
///
/// # Errors
///
/// The reason, as text for people, when `h` cannot be kept
/// ([`Handwriting::check`]), does not belong to `placed`, or there is no
/// object `id`. Nothing is changed then.
pub fn set(
    doc: &mut Document,
    id: ObjectId,
    h: Handwriting,
    placed: &Placed,
) -> Result<(), String> {
    let lead = doc
        .get(id)
        .ok_or_else(|| format!("no object with id {}", id.0))?;
    let group = lead.link_group;
    let old = lead.handwriting.as_ref().map(name_of);
    let new = name_of(&h);
    let copies: Vec<_> = doc
        .objects
        .iter()
        .filter(|o| o.id != id && group.is_some() && o.link_group == group)
        .map(|o| (o.id, Seat::of(o)))
        .collect();
    let mut ink = Rect::ZERO;
    if let Some(o) = doc.get_mut(id) {
        set_one(o, h, placed)?;
        ink = o.local_bounds;
    }
    doc.spread_shared(id);
    for (id, seat) in copies {
        if let Some(o) = doc.get_mut(id) {
            o.transform = on_mat(seat, placed.baseline, ink);
            follow_name(o, old.as_deref(), &new);
        }
    }
    Ok(())
}
