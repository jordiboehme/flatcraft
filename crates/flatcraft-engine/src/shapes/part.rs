//! Break Apart: the parts of one object, one per shown shape with its
//! shown holes and its edits baked in, and the SVG a part is built from.
//!
//! A part keeps the real curves of its rings in the original's local mm,
//! each ring in the paint of its own base path, so its cut is what the
//! original cut there. Shown outer rings of one base path whose lines
//! cross stay one part: a non-zero path paints their union, and cut apart
//! they would cut the edges inside it.
//!
//! [`build`] makes a part ready to become an object of its own, and
//! [`place`] puts such parts in the place of the object they come from.

use std::fmt::Write;
use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId, Source, StepId};
use flatcraft_core::geometry::{self, Cap, CutPath, FillRule, Join};
use flatcraft_core::line_style::{LineStyle, RingId, StyleBasis};
use kurbo::{BezPath, Point, Rect};

use super::apply::{RingEdits, bounds_of, lines_cross};
use super::index::subpaths;
use super::view::{base_now, index_now};
use crate::memo;
use crate::offset::object::rebase;
use crate::session::CommandError;

/// One part: its paths, and its base rings, sorted (the order its
/// subpaths are written in, path by path).
pub type Part = (Vec<CutPath>, Vec<usize>);

/// The most parts one object breaks into.
pub const MAX_PARTS: usize = 500;

/// A side of a part's page shorter than this, in mm (a straight line's box
/// has no height), is made [`MIN_PAGE_MM`] long: an SVG page needs a size.
const FLAT_SIDE_MM: f64 = 1e-3;

/// How long a flat side of a part's page is made, in mm.
const MIN_PAGE_MM: f64 = 1.0;

/// The stroke width, in mm, of a path that has neither fill nor stroke:
/// the importer skips unpainted paths, so such a path is written with a
/// thin stroke, as the outline cache SVG does.
const HAIRLINE_MM: f64 = 0.1;

/// The parts of `o`, one per shown shape in base order: its outer ring and
/// its shown holes, edits baked in, in the original's local mm. Each base
/// path gives one path per part with the part's rings of it as subpaths,
/// in its own paint, colour and label. An island is a part of its own; a
/// hidden hole is left out (it fills). Shown outer rings of the same base
/// path whose placed lines cross are one part, with all their holes.
pub fn parts(o: &Object) -> Vec<Vec<CutPath>> {
    parts_at_most(o, usize::MAX)
        .unwrap_or_default()
        .into_iter()
        .map(|(paths, _)| paths)
        .collect()
}

/// [`parts`], or the number of shown shapes when they make more than `max`
/// parts. Shapes of different base paths are never one part, so with more
/// such paths than `max` it says so before pairing any shapes.
/// Each part comes with its base rings ([`Part`]).
pub fn parts_at_most(o: &Object, max: usize) -> Result<Vec<Part>, usize> {
    let base = base_now(o);
    let index = index_now(o);
    let edits = o.shapes.as_ref().map_or(&[][..], |s| &s.edits[..]);
    let edits = RingEdits::new(&index, edits);
    let shown: Vec<usize> = (0..index.shapes.len())
        .filter(|&s| !edits.hidden(index.shapes[s].outer))
        .collect();
    let path_of = |k: usize| index.rings[index.shapes[shown[k]].outer].path;
    let mut paths: Vec<usize> = (0..shown.len()).map(path_of).collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.len() > max {
        return Err(shown.len());
    }
    let placed: Vec<_> = (0..index.rings.len()).map(|r| edits.placed(r)).collect();

    // Shown closed outer rings of one base path whose lines cross are
    // joined. Per path, left to right: a ring is only tested against the
    // ones that start before its box ends.
    let mut root: Vec<usize> = (0..shown.len()).collect();
    let ring_of = |k: usize| index.shapes[shown[k]].outer;
    let flat = |k: usize| -> Option<(Vec<Point>, Rect)> {
        let r = ring_of(k);
        let ring = &index.rings[r];
        if !ring.closed || ring.flat.is_empty() {
            return None;
        }
        let points: Vec<Point> = ring.flat.iter().map(|p| placed[r] * *p).collect();
        let bounds = bounds_of(&points);
        Some((points, bounds))
    };
    let outers: Vec<Option<(Vec<Point>, Rect)>> = (0..shown.len()).map(flat).collect();
    let mut order: Vec<(usize, &[Point], Rect)> = outers
        .iter()
        .enumerate()
        .filter_map(|(k, o)| o.as_ref().map(|(p, b)| (k, &p[..], *b)))
        .collect();
    order.sort_by(|a, b| {
        path_of(a.0)
            .cmp(&path_of(b.0))
            .then(a.2.x0.total_cmp(&b.2.x0))
    });
    for (i, &(a, pa, ba)) in order.iter().enumerate() {
        for &(b, pb, bb) in &order[i + 1..] {
            if path_of(b) != path_of(a) || bb.x0 > ba.x1 {
                break;
            }
            if ba.overlaps(bb) && lines_cross(pa, true, pb, true) {
                let (ra, rb) = (find(&mut root, a), find(&mut root, b));
                root[ra.max(rb)] = ra.min(rb);
            }
        }
    }

    // The rings of each part, in base order; parts in the order of their
    // first shape.
    let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
    for k in 0..shown.len() {
        let shape = &index.shapes[shown[k]];
        let rings = std::iter::once(shape.outer)
            .chain(shape.holes.iter().copied().filter(|&h| !edits.hidden(h)))
            .collect::<Vec<_>>();
        let r = find(&mut root, k);
        match groups.iter_mut().find(|(g, _)| *g == r) {
            Some((_, list)) => list.extend(rings),
            None => groups.push((r, rings)),
        }
    }

    if groups.len() > max {
        return Err(shown.len());
    }
    let subs: Vec<Vec<(BezPath, bool)>> = base.iter().map(|p| subpaths(&p.path)).collect();
    Ok(groups
        .into_iter()
        .map(|(_, mut rings)| {
            rings.sort_unstable();
            let mut out: Vec<CutPath> = Vec::new();
            let mut last_path = None;
            for &r in &rings {
                let ring = &index.rings[r];
                let part = placed[r] * subs[ring.path][ring.sub].0.clone();
                if last_path == Some(ring.path) {
                    out.last_mut()
                        .expect("a path was started")
                        .path
                        .extend(part);
                } else {
                    let from = &base[ring.path];
                    out.push(CutPath {
                        path: part,
                        color: from.color,
                        label: from.label.clone(),
                        paint: from.paint,
                    });
                    last_path = Some(ring.path);
                }
            }
            (out, rings)
        })
        .collect())
}

/// The root of `a` in the union-find `root`.
fn find(root: &mut [usize], mut a: usize) -> usize {
    while root[a] != a {
        root[a] = root[root[a]];
        a = root[a];
    }
    a
}

/// How many shapes of `o` make no part: their outer ring or line is
/// hidden, by its own edit or by a ring that holds it. A hidden hole fills
/// and is not counted.
pub fn hidden_shapes(o: &Object) -> usize {
    let index = index_now(o);
    let edits = o.shapes.as_ref().map_or(&[][..], |s| &s.edits[..]);
    let edits = RingEdits::new(&index, edits);
    index
        .shapes
        .iter()
        .filter(|s| edits.hidden(s.outer))
        .count()
}

/// The page of a part whose paths have the box `bounds`: the box, a flat
/// side made [`MIN_PAGE_MM`] long from its top-left.
pub fn page_of(bounds: Rect) -> Rect {
    let side = |v: f64| if v < FLAT_SIDE_MM { MIN_PAGE_MM } else { v };
    Rect::new(
        bounds.x0,
        bounds.y0,
        bounds.x0 + side(bounds.width()),
        bounds.y0 + side(bounds.height()),
    )
}

/// One part of an object, ready to become an object of its own.
pub(crate) struct Built {
    /// Its paths in the original's local mm.
    paths: Vec<CutPath>,
    /// The style of each of its rings in the original, one per ring, in the
    /// order its subpaths are written.
    styles: Vec<LineStyle>,
    /// Its page in the original's local mm.
    page: Rect,
    bytes: Arc<[u8]>,
    /// The import of `bytes`.
    import: memo::Svg,
}

/// Writes `paths` (in `o`'s local mm) as an SVG and imports it. `styles`:
/// one per ring, in the order the subpaths are written. A path of an SVG
/// or a PDF without a colour has a gradient or a pattern and stays without
/// one; those of a traced picture become black. (The letters of a text are
/// black already.)
pub(crate) fn build(
    o: &Object,
    paths: Vec<CutPath>,
    styles: Vec<LineStyle>,
) -> Result<Built, CommandError> {
    let page = page_of(geometry::bounds(&paths).unwrap_or(Rect::ZERO));
    let colourless = match o.source {
        Source::Svg { .. } | Source::Pdf { .. } | Source::Dxf { .. } => Colourless::Mixed,
        Source::Raster { .. } => Colourless::Black,
    };
    let bytes: Arc<[u8]> = Arc::from(part_svg(&paths, page, colourless).into_bytes());
    let import = memo::svg(&bytes, memo::Fonts::ForDocument).map_err(|e| {
        CommandError::Failed(format!(
            "internal: a part of '{}' does not import: {e}",
            o.name
        ))
    })?;
    Ok(Built {
        paths,
        styles,
        page,
        bytes,
        import,
    })
}

/// Puts `parts` (name, step, part) in the place of object `id`, in order,
/// each with the object's placement, visibility, cut switch, cut options,
/// keep mode and parent. The object is gone afterwards; it must exist.
///
/// Left to the caller, who knows what the parts are to each other: a group
/// around them, and that no group ends up in two steps; the outlines
/// (their sources), bridges (their hosts) and projections that name the
/// object; and the selection.
pub(crate) fn place(
    doc: &mut Document,
    id: ObjectId,
    parts: Vec<(String, StepId, Built)>,
) -> Vec<ObjectId> {
    let orig = doc.get(id).expect("the caller has the object").clone();
    let placement = orig.transform.affine(orig.local_bounds);
    let mut ids = Vec::with_capacity(parts.len());
    for (name, step, part) in parts {
        let source = Source::Svg {
            name: format!("{name}.svg"),
            bytes: part.bytes,
        };
        let new = doc.add(name, source, part.paths);
        let o = doc.get_mut(new).expect("added above");
        o.transform = orig.transform;
        o.transform.center_mm = placement * o.local_bounds.center();
        o.frame = part.page;
        o.visible = orig.visible;
        o.cut_enabled = orig.cut_enabled;
        o.cut = orig.cut;
        o.keep = orig.keep;
        o.step = step;
        o.parent = orig.parent;
        // Local 0,0 at the page's top-left, then the geometry its own SVG
        // gives, so an open or a reload builds the same in the same place.
        rebase(o);
        let (import, paths) = part.import;
        let bounds = geometry::bounds(&paths).unwrap_or(Rect::ZERO);
        o.share_geometry_anchored(paths, bounds, import.page_frame_mm);
        style_part(o, &orig.line_style, &part.styles);
        ids.push(new);
    }
    let at = doc
        .objects
        .iter()
        .position(|o| o.id == id)
        .expect("the caller has the object");
    let parts = doc.objects.split_off(doc.objects.len() - ids.len());
    doc.objects.splice(at..=at, parts);
    ids
}

/// Gives part `o` the styles of its rings `styles` (in the order its
/// subpaths are written): one style for all of them becomes the part's
/// own, else the part takes `object` (the original's style) and each ring
/// of another style an exception by its key. When the part's rings do not
/// match `styles` one to one, which is an internal error, it keeps
/// `object` alone.
fn style_part(o: &mut Object, object: &LineStyle, styles: &[LineStyle]) {
    debug_assert_eq!(
        index_now(o).rings.len(),
        styles.len(),
        "one style per ring of '{}'",
        o.name
    );
    if let Some(first) = styles.first()
        && styles.iter().all(|s| s == first)
    {
        o.line_style = first.clone();
        return;
    }
    o.line_style = object.clone();
    let index = index_now(o);
    if index.rings.len() != styles.len() {
        return;
    }
    for (ring, style) in index.rings.iter().zip(styles) {
        o.line_styles
            .set(RingId::Ring(ring.key), Some(style.clone()), object);
    }
    o.line_styles.basis = StyleBasis(Some(base_now(o)));
}

/// How a path without a colour is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colourless {
    /// Black, so an import gives it that colour.
    Black,
    /// In a gradient, so an import gives it no colour again.
    Mixed,
}

/// An id for the gradient that no label of `paths` has: with two elements
/// of one id the paint could find the wrong one, and the path be lost.
fn mixed_id(paths: &[CutPath]) -> String {
    let mut id = String::from("mixed");
    while paths.iter().any(|p| p.label.as_deref() == Some(&id)) {
        id.push('_');
    }
    id
}

/// The SVG of a part: `paths` in mm on a page that is `frame`, so an
/// import gives them moved by minus the frame's top-left. One `<path>` per
/// path with its fill (colour and rule, or none) and its stroke (colour,
/// width, join and cap), in a `<g id>` of its label. A path with neither
/// fill nor stroke gets a thin stroke, as the importer skips unpainted
/// paths. A path without a colour is written as `colourless` says.
pub fn part_svg(paths: &[CutPath], frame: Rect, colourless: Colourless) -> String {
    let (x0, y0, w, h) = (frame.x0, frame.y0, frame.width(), frame.height());
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{x0} {y0} {w} {h}" preserveAspectRatio="none">"#
    );
    let mixed = (colourless == Colourless::Mixed && paths.iter().any(|p| p.color.is_none()))
        .then(|| mixed_id(paths));
    if let Some(id) = &mixed {
        // In page units with two stops: usvg drops a gradient in box units
        // on a flat line, and turns one with fewer than two stops into a
        // plain colour.
        let x1 = x0 + w;
        let _ = write!(
            svg,
            r##"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{x0}" y1="{y0}" x2="{x1}" y2="{y0}"><stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#808080"/></linearGradient>"##
        );
    }
    for p in paths {
        if let Some(label) = &p.label {
            let _ = write!(svg, r#"<g id="{}">"#, escaped(label));
        }
        let colour = match (p.color, &mixed) {
            (None, Some(id)) => format!("url(#{id})"),
            (color, _) => {
                let [r, g, b] = color.unwrap_or([0, 0, 0]);
                format!("#{r:02x}{g:02x}{b:02x}")
            }
        };
        let _ = write!(svg, r#"<path d="{}""#, p.path.to_svg());
        match p.paint.fill {
            None => svg.push_str(r#" fill="none""#),
            Some(rule) => {
                let rule = match rule {
                    FillRule::NonZero => "nonzero",
                    FillRule::EvenOdd => "evenodd",
                };
                let _ = write!(svg, r#" fill="{colour}" fill-rule="{rule}""#);
            }
        }
        match p.paint.stroke {
            Some(s) => {
                let _ = write!(svg, r#" stroke="{colour}" stroke-width="{}""#, s.width_mm);
                match s.join {
                    Join::Miter { limit } => {
                        let _ = write!(
                            svg,
                            r#" stroke-linejoin="miter" stroke-miterlimit="{limit}""#
                        );
                    }
                    Join::Round => svg.push_str(r#" stroke-linejoin="round""#),
                    Join::Bevel => svg.push_str(r#" stroke-linejoin="bevel""#),
                }
                let cap = match s.cap {
                    Cap::Butt => "butt",
                    Cap::Round => "round",
                    Cap::Square => "square",
                };
                let _ = write!(svg, r#" stroke-linecap="{cap}""#);
            }
            None if p.paint.fill.is_none() => {
                let _ = write!(svg, r#" stroke="{colour}" stroke-width="{HAIRLINE_MM}""#);
            }
            None => {}
        }
        svg.push_str("/>");
        if p.label.is_some() {
            svg.push_str("</g>");
        }
    }
    svg.push_str("</svg>");
    svg
}

/// `text` for an XML attribute value.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
