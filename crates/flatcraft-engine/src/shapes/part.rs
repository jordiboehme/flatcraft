//! Break Apart: the parts of one object, one per shown shape with its
//! shown holes and its edits baked in, and the SVG a part is built from.
//!
//! A part keeps the real curves of its rings in the original's local mm,
//! each ring in the paint of its own base path, so its cut is what the
//! original cut there. Shown outer rings of one base path whose lines
//! cross stay one part: a non-zero path paints their union, and cut apart
//! they would cut the edges inside it.

use std::fmt::Write;

use flatcraft_core::document::Object;
use flatcraft_core::geometry::{Cap, CutPath, FillRule, Join};
use kurbo::{BezPath, Point, Rect};

use super::apply::{RingEdits, bounds_of, lines_cross};
use super::index::subpaths;
use super::view::{base_now, index_now};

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

/// The SVG of a part: `paths` in mm on a page that is `frame`, so an
/// import gives them moved by minus the frame's top-left. One `<path>` per
/// path with its fill (colour and rule, or none) and its stroke (colour,
/// width, join and cap), in a `<g id>` of its label. A path with neither
/// fill nor stroke gets a thin stroke, as the importer skips unpainted
/// paths. A colourless path is written black.
pub fn part_svg(paths: &[CutPath], frame: Rect) -> String {
    let (x0, y0, w, h) = (frame.x0, frame.y0, frame.width(), frame.height());
    let mut svg = String::new();
    let _ = write!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{x0} {y0} {w} {h}" preserveAspectRatio="none">"#
    );
    for p in paths {
        if let Some(label) = &p.label {
            let _ = write!(svg, r#"<g id="{}">"#, escaped(label));
        }
        let [r, g, b] = p.color.unwrap_or([0, 0, 0]);
        let colour = format!("#{r:02x}{g:02x}{b:02x}");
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
