//! Keeps a bad SVG from hanging or ending FlatCraft. usvg turns arcs into
//! curves without a limit, calls itself for every extra `z` of a path and
//! copies what `use` names as often as it is named. These checks run on
//! the parsed XML, so entities, quotes and gzip hide nothing.
//!
//! usvg 0.51 reads path data from two attributes only: `d` of `path` and
//! `path` of `textPath`. It takes neither from `style` nor from a style
//! sheet. Clips, masks, markers, patterns and `use` all name such elements.

use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;
use std::str::FromStr;

use kurbo::{Arc, PathEl, Point, SvgArc, Vec2};
use svgtypes::{IRI, Length, LengthUnit, PathParser, PathSegment, PointsParser, ViewBox};
use usvg::roxmltree::{self, Attribute, Document, Node};

use crate::ImportError;

/// The most lines and curves a file may draw, copies made by `use`
/// included. The largest benchmark drawing has about 1600, and a file of
/// 50 MB made of plain points about this many.
pub const MAX_SEGMENTS: usize = 5_000_000;

/// The most curves one arc may become. The number grows with the sixth
/// root of the radius: a full turn needs about 50 at a radius of 1e9 px,
/// and this many at about 1e17 px.
pub const MAX_ARC_CURVES: usize = 1000;

/// From this many on, closes in a row are cut down to one. Fewer are left
/// to usvg, which reads them as one.
const MAX_CLOSES: usize = 100;

/// The most arcs in a row that draw nothing (their radius is so large that
/// the turn rounds to zero). svgtypes calls itself for each of them.
const MAX_EMPTY_ARCS: usize = 100;

/// The tolerance svgtypes and usvg turn arcs into curves with.
const ARC_TOLERANCE: f64 = 0.1;

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";

/// The name of an SVG element; `None` for text and foreign elements, which
/// usvg skips.
fn svg_name<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let tag = node.tag_name();
    (node.is_element() && matches!(tag.namespace(), None | Some(SVG_NS))).then(|| tag.name())
}

/// The attributes of `node` that hold path data.
fn path_data<'a, 'input>(
    node: Node<'a, 'input>,
) -> impl Iterator<Item = Attribute<'a, 'input>> + use<'a, 'input> {
    let name = match svg_name(node) {
        Some("path") => Some("d"),
        Some("textPath") => Some("path"),
        _ => None,
    };
    node.attributes().filter(move |a| Some(a.name()) == name)
}

/// White space in path data, as svgtypes knows it.
fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// The most closes in a row in the path data `d`.
fn closes_in_a_row(d: &str) -> usize {
    let (mut run, mut most) = (0, 0);
    for c in d.chars().filter(|c| !is_space(*c)) {
        run = if matches!(c, 'z' | 'Z') { run + 1 } else { 0 };
        most = most.max(run);
    }
    most
}

/// `d` with each run of closes cut down to its first one. It ends at the
/// first character path data cannot have, where usvg stops reading too, so
/// it needs no escapes in XML.
fn close_once(d: &str) -> String {
    let mut out = String::new();
    let mut closed = false;
    for c in d.chars() {
        if is_space(c) {
            out.push(' ');
            continue;
        }
        if !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.' | ',')) {
            break;
        }
        let close = matches!(c, 'z' | 'Z');
        if !(close && closed) {
            out.push(c);
        }
        closed = close;
    }
    out
}

/// `text`, the source of `xml`, with long runs of closes in its paths cut
/// down to one, which draws the same. `None` when it has none.
pub(super) fn without_extra_closes(text: &str, xml: &Document) -> Option<String> {
    // By place in the text: a path in an entity is there once and in the
    // document as often as it is named.
    let mut edits = BTreeMap::new();
    for a in xml.descendants().flat_map(path_data) {
        if closes_in_a_row(a.value()) > MAX_CLOSES {
            let range = a.range_value();
            edits.insert(range.start, (range.end, close_once(a.value())));
        }
    }
    if edits.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, (end, data)) in edits {
        out.push_str(text.get(at..start)?);
        out.push_str(&data);
        at = end;
    }
    out.push_str(text.get(at..)?);
    Some(out)
}

/// Refuses text elements nested deeper than usvg allows for all others. It
/// does not check those itself.
pub(super) fn check_text_depth(xml: &Document) -> Result<(), roxmltree::Error> {
    // How deep each node is in its text; 0 outside of text. A parent comes
    // before its children.
    let mut depth: Vec<u32> = Vec::new();
    for node in xml.descendants() {
        let parent = node.parent().map_or(0, |p| depth[p.id().get_usize()]);
        let in_text = parent > 0 || svg_name(node) == Some("text");
        depth.push(if in_text { parent + 1 } else { 0 });
        if parent > usvg::DEFAULT_MAX_DEPTH {
            return Err(roxmltree::Error::NodesLimitReached);
        }
    }
    Ok(())
}

/// The lines and curves the document draws, each `use` counted as a copy.
/// What is only defined counts too. More than `max` is an error, and so is
/// an arc that would become too many curves.
pub(super) fn drawn_segments(xml: &Document, max: usize) -> Result<usize, ImportError> {
    let mut ids = std::collections::HashMap::new();
    let mut nodes = 0;
    for node in xml.descendants() {
        nodes += 1;
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node);
        }
    }
    let viewport = largest_viewport(xml);
    // Children and the target of a `use` first, without recursion. A `use`
    // that names itself through others finds a 0 here; usvg drops or
    // refuses it.
    let mut counts = vec![0usize; nodes];
    let mut seen = vec![false; nodes];
    let mut stack = vec![(xml.root(), false)];
    while let Some((node, inner_done)) = stack.pop() {
        let at = node.id().get_usize();
        let target = used(node).and_then(|id| ids.get(id).copied());
        if inner_done {
            let inner = node.children().chain(target);
            let n = inner.fold(own_segments(node, viewport)?, |n, c| {
                n.saturating_add(counts[c.id().get_usize()])
            });
            if n > max {
                return Err(ImportError::TooManySegments);
            }
            counts[at] = n;
        } else if !std::mem::replace(&mut seen[at], true) {
            stack.push((node, true));
            stack.extend(node.children().chain(target).map(|c| (c, false)));
        }
    }
    Ok(counts[xml.root().id().get_usize()])
}

/// The id a `use` names. An `href` without a prefix wins, as in usvg.
fn used<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    if svg_name(node) != Some("use") {
        return None;
    }
    let href = |ns| {
        node.attributes()
            .find(|a| a.name() == "href" && a.namespace() == ns)
    };
    let link = href(None).or_else(|| href(Some(XLINK_NS)))?;
    IRI::from_str(link.value()).ok().map(|iri| iri.0)
}

/// The lines and curves of `node` alone.
fn own_segments(node: Node, viewport: f64) -> Result<usize, ImportError> {
    let px = |name| length_px(node, name, viewport);
    let radius = || px("rx").max(px("ry"));
    match svg_name(node) {
        Some("path" | "textPath") => {
            let mut n = 0;
            for a in path_data(node) {
                n += path_segments(a.value())?;
            }
            Ok(n)
        }
        Some("polyline" | "polygon") => Ok(node
            .attribute("points")
            .map_or(0, |p| PointsParser::from(p).count())),
        Some("circle") => ellipse_segments(px("r")),
        Some("ellipse") => ellipse_segments(radius()),
        // usvg cuts a corner radius down to half of the side.
        Some("rect") => ellipse_segments(radius().min(px("width").max(px("height")) / 2.0)),
        _ => Ok(0),
    }
}

/// The segments of an ellipse or a rounded rect: usvg draws four quarter
/// turns.
fn ellipse_segments(radius: f64) -> Result<usize, ImportError> {
    let quarter = Arc::new(Point::ZERO, (radius, radius), 0.0, FRAC_PI_2, 0.0);
    Ok(4 * arc_curves(quarter)?.0 + 4)
}

/// How many curves `arc` becomes, and where the last one ends.
fn arc_curves(arc: Arc) -> Result<(usize, Option<Point>), ImportError> {
    let (mut n, mut end) = (0, None);
    for el in arc.append_iter(ARC_TOLERANCE) {
        n += 1;
        if n > MAX_ARC_CURVES {
            return Err(ImportError::CurveTooLarge);
        }
        if let PathEl::CurveTo(_, _, p) = el {
            end = Some(p);
        }
    }
    Ok((n, end))
}

/// The segments of the path data `d`, up to where it breaks.
fn path_segments(d: &str) -> Result<usize, ImportError> {
    let (mut n, mut empty) = (0, 0);
    // Where an arc starts decides its size, so the place is kept the way
    // svgtypes does it.
    let (mut start, mut at) = (Point::ZERO, Point::ZERO);
    for seg in PathParser::from(d).map_while(Result::ok) {
        let from = if seg.is_abs() { Point::ZERO } else { at };
        let to = |x, y| from + Vec2::new(x, y);
        let mut drawn = 1;
        at = match seg {
            PathSegment::MoveTo { x, y, .. } => {
                start = to(x, y);
                start
            }
            PathSegment::LineTo { x, y, .. }
            | PathSegment::CurveTo { x, y, .. }
            | PathSegment::SmoothCurveTo { x, y, .. }
            | PathSegment::Quadratic { x, y, .. }
            | PathSegment::SmoothQuadratic { x, y, .. } => to(x, y),
            PathSegment::HorizontalLineTo { x, .. } => Point::new(to(x, 0.0).x, at.y),
            PathSegment::VerticalLineTo { y, .. } => Point::new(at.x, to(0.0, y).y),
            PathSegment::EllipticalArc {
                rx,
                ry,
                x_axis_rotation,
                large_arc,
                sweep,
                x,
                y,
                ..
            } => {
                let arc = Arc::from_svg_arc(&SvgArc {
                    from: at,
                    to: to(x, y),
                    radii: Vec2::new(rx, ry),
                    x_rotation: x_axis_rotation.to_radians(),
                    large_arc,
                    sweep,
                });
                match arc {
                    Some(arc) => {
                        let (curves, end) = arc_curves(arc)?;
                        drawn = curves;
                        end.unwrap_or(at)
                    }
                    // A straight line.
                    None => to(x, y),
                }
            }
            PathSegment::ClosePath { .. } => start,
        };
        n += drawn;
        empty = if drawn == 0 { empty + 1 } else { 0 };
        if empty > MAX_EMPTY_ARCS {
            return Err(ImportError::CurveTooLarge);
        }
    }
    Ok(n)
}

/// The length `name` of `node` in px, only to tell a sane size from one
/// that is not: a percentage is of the largest viewport in the file, and a
/// font is taken as one inch high.
fn length_px(node: Node, name: &str, viewport: f64) -> f64 {
    let length = node.attribute(name).and_then(|v| Length::from_str(v).ok());
    length.map_or(0.0, |l| {
        l.number
            * match l.unit {
                LengthUnit::Percent => viewport / 100.0,
                LengthUnit::None | LengthUnit::Px => 1.0,
                _ => 96.0,
            }
    })
}

/// The largest side a percentage in the document can be of, in px.
fn largest_viewport(xml: &Document) -> f64 {
    // usvg's page size when the file names none.
    let mut largest: f64 = 100.0;
    for node in xml.descendants() {
        if matches!(svg_name(node), Some("svg" | "symbol" | "use")) {
            let view = node.attribute("viewBox");
            if let Some(v) = view.and_then(|v| ViewBox::from_str(v).ok()) {
                largest = largest.max(v.w).max(v.h);
            }
            for side in ["width", "height"] {
                largest = largest.max(length_px(node, side, 100.0));
            }
        }
    }
    largest
}
