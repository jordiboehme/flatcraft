//! Builds a text object: lays out its words, unites the letters into
//! clean rings, writes `text.svg` and reads the geometry back from it, as
//! an open would.

use std::sync::Arc;

use flatcraft_core::document::{Object, Source, StrokeMode};
use flatcraft_core::geometry::bounds;
use flatcraft_core::text::Text;
use flatcraft_import::text::layout::{Layout, Settings, layout, placed_outline};
use flatcraft_import::text::library::Face;
use i_overlay::core::overlay_rule::OverlayRule;
use kurbo::{PathEl, Point, Rect, Vec2};

use super::{Built, SOURCE_NAME, anchor_on_mat, svg};
use crate::cutgeom::Contour;
use crate::offset::overlay;

/// How closely the letters' curves are followed, mm.
const FLATTEN_MM: f64 = 0.01;

/// The room around the ink on a text's page, mm.
const MARGIN_MM: f64 = 1.0;

/// Makes `o` the text `t` set in `face`: its geometry, its `text.svg`
/// source and its page frame, with `t` and its findings stored. The
/// alignment point of the first baseline stays where it was on the mat
/// (for an object that was no text yet: its local 0,0). Its strokes are
/// always cut along their middle. Single-line faces
/// and centre lines are built as outlines for now.
pub fn build(o: &mut Object, mut t: Text, face: &Face) -> Result<Built, String> {
    let anchor = anchor_on_mat(o);
    let l = layout(
        face,
        &Settings {
            string: &t.string,
            size_mm: t.size_mm,
            letter_spacing_mm: t.letter_spacing_mm,
            line_spacing: t.line_spacing,
            align: t.align,
        },
    );
    let mut rings = outline_rings(face, &l, t.join_letters);
    let lines: Vec<Contour> = Vec::new();

    // The page starts 1 mm above and left of the ink; the layout's 0,0
    // sits at `-origin` on it.
    let ink = ink_box(&rings, &lines);
    let (origin, page) = match ink {
        Some(b) => (
            Vec2::new(b.x0 - MARGIN_MM, b.y0 - MARGIN_MM),
            Rect::new(
                0.0,
                0.0,
                b.width() + 2.0 * MARGIN_MM,
                b.height() + 2.0 * MARGIN_MM,
            ),
        ),
        None => (Vec2::ZERO, Rect::new(0.0, 0.0, 1.0, 1.0)),
    };
    for ring in &mut rings {
        for p in ring.iter_mut() {
            *p = [p[0] - origin.x, p[1] - origin.y];
        }
    }
    let bytes: Arc<[u8]> = Arc::from(svg(&rings, &lines, page).into_bytes());
    let source = Source::Svg {
        name: SOURCE_NAME.into(),
        bytes: bytes.clone(),
    };
    let read = crate::commands::sources::rebuild(&source, &bytes, 0.0)
        .map_err(|e| format!("the outlines of the text could not be read back: {e}"))?;

    let built = Built {
        missing_chars: l.missing.clone(),
        wide_letters: 0,
        single_line: false,
        has_paths: !rings.is_empty() || !lines.is_empty(),
    };
    t.baseline = [-origin.x, -origin.y];
    t.missing_chars = built.missing_chars.clone();
    t.wide_letters = built.wide_letters;
    t.single_line = built.single_line;
    debug_assert!(t.check().is_ok(), "{:?}", t.check());

    o.source = source;
    // The paths of `text.svg` are strokes only so the importer keeps open
    // lines: each is cut once along its middle, never as a stroke outline.
    o.cut.strokes = StrokeMode::CentreLine;
    o.cut.auto_threshold_mm = None;
    let local_bounds = bounds(&read.paths).unwrap_or(Rect::ZERO);
    o.share_geometry_anchored(read.paths, local_bounds, read.frame);
    o.text = Some(t);
    let moved = anchor - anchor_on_mat(o);
    o.transform.center_mm += moved;
    Ok(built)
}

/// The rings of the letters of `l`, united per line (`join`) or per glyph,
/// non-zero, so overlapping contours become one clean shape.
fn outline_rings(face: &Face, l: &Layout, join: bool) -> Vec<Contour> {
    let mut rings = Vec::new();
    for line in &l.lines {
        let mut subject = Vec::new();
        for g in &line.glyphs {
            let Some(path) = placed_outline(face, l, g) else {
                continue;
            };
            let mut contours = Vec::new();
            flatten(&path, &mut contours);
            if join {
                subject.append(&mut contours);
            } else {
                unite(&contours, &mut rings);
            }
        }
        if join {
            unite(&subject, &mut rings);
        }
    }
    rings
}

/// Unites `contours` (non-zero) and adds the rings of the result.
fn unite(contours: &[Contour], rings: &mut Vec<Contour>) {
    for shape in overlay(contours, &[], OverlayRule::Subject) {
        rings.extend(shape.into_iter().filter(|c| c.len() >= 3));
    }
}

/// The closed contours of `path`, flattened to [`FLATTEN_MM`], without a
/// last point that repeats the first.
fn flatten(path: &kurbo::BezPath, out: &mut Vec<Contour>) {
    fn finish(c: &mut Contour, out: &mut Vec<Contour>) {
        if c.len() > 1 && c.first() == c.last() {
            c.pop();
        }
        if c.len() >= 3 {
            out.push(std::mem::take(c));
        } else {
            c.clear();
        }
    }
    let mut c: Contour = Vec::new();
    kurbo::flatten(path.elements().iter().copied(), FLATTEN_MM, |el| match el {
        PathEl::MoveTo(p) => {
            finish(&mut c, out);
            c.push([p.x, p.y]);
        }
        PathEl::LineTo(p) => c.push([p.x, p.y]),
        PathEl::ClosePath => finish(&mut c, out),
        // `flatten` gives only lines.
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
    });
    finish(&mut c, out);
}

/// The box of every point of `rings` and `lines`.
fn ink_box(rings: &[Contour], lines: &[Contour]) -> Option<Rect> {
    rings
        .iter()
        .chain(lines)
        .flatten()
        .map(|p| Rect::from_points(Point::new(p[0], p[1]), Point::new(p[0], p[1])))
        .reduce(|a, b| a.union(b))
}
