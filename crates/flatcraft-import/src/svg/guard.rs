//! Keeps a bad SVG from hanging or ending FlatCraft. usvg turns arcs into
//! curves without a limit, calls itself for every extra `z` of a path and
//! draws what `use`, `tref` and markers name as often as it is named. These
//! checks run on the parsed XML, so entities, quotes and gzip hide nothing.
//!
//! usvg 0.51 reads path data from two attributes only: `d` of `path` and
//! `path` of `textPath`. It takes neither from `style` nor from a style
//! sheet.
//!
//! Not checked: masks, clips and patterns used many times over many levels,
//! long chains of patterns, very large style sheets, and entities that
//! unpack to a lot, which the XML parser does before.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::FRAC_PI_2;
use std::str::FromStr;

use kurbo::{Arc, PathEl, Point, SvgArc, Vec2};
use svgtypes::{
    FuncIRI, IRI, Length, LengthListParser, LengthUnit, PathParser, PathSegment, PointsParser,
    ViewBox,
};
use usvg::roxmltree::{self, Attribute, Document, Node};

use crate::ImportError;

/// The most lines and curves a file may draw, counting the copies made by
/// `use`, `tref` and markers, and text at [`LETTER_SEGMENTS`] a letter. It
/// is an estimate, not a promise: what is only defined counts too, and some
/// fonts have far heavier letters. The largest benchmark drawing has about
/// 1600, and a file of 50 MB made of plain points about this many.
pub const MAX_SEGMENTS: usize = 5_000_000;

/// The most lines and curves one import may keep, over all its files and
/// pages. Every page of a PDF may have [`MAX_SEGMENTS`] and there can be
/// thousands of them, all drawn by one small stream. A million takes about
/// 100 MB to keep. A path takes as much as [`PATH_SEGMENTS`] lines beside
/// its own, so it counts as that many more. So this is about 1 GB whether
/// the paths are long or short, and the checks of an import this large take
/// about as much again for a moment, or more.
pub const MAX_IMPORT_SEGMENTS: usize = 10_000_000;

/// How many lines a path counts beside its own for [`MAX_IMPORT_SEGMENTS`]:
/// its colour, name and place in the lists take memory too.
pub const PATH_SEGMENTS: usize = 7;

/// The most curves one arc may become. The number grows with the sixth
/// root of the radius: a full turn needs about 50 at a radius of 1e9 px,
/// and this many at about 1e17 px.
pub const MAX_ARC_CURVES: usize = 1000;

/// What one letter counts as. Of 414 font families on a Mac, 95 in 100 have
/// about 52 segments or fewer in a Latin letter, half have 25 or fewer; a
/// few rough or ornate ones have up to 900.
const LETTER_SEGMENTS: usize = 50;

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
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// The name of an SVG element; `None` for text and foreign elements, which
/// usvg skips.
fn svg_name<'a>(node: Node<'a, '_>) -> Option<&'a str> {
    let tag = node.tag_name();
    (node.is_element() && matches!(tag.namespace(), None | Some(SVG_NS))).then(|| tag.name())
}

/// The attributes `name` of `node` that usvg reads: it skips those of a
/// foreign namespace.
fn attributes<'a, 'input>(
    node: Node<'a, 'input>,
    name: &str,
) -> impl Iterator<Item = Attribute<'a, 'input>> {
    node.attributes().filter(move |a| {
        a.name() == name
            && matches!(
                a.namespace(),
                None | Some(SVG_NS) | Some(XLINK_NS) | Some(XML_NS)
            )
    })
}

/// The attributes of `node` that hold path data.
fn path_data<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Attribute<'a, 'input>> {
    let name = match svg_name(node) {
        Some("path") => Some("d"),
        Some("textPath") => Some("path"),
        _ => None,
    };
    name.into_iter()
        .flat_map(move |name| attributes(node, name))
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

/// What a node and all in it draw.
#[derive(Default, Clone, Copy)]
struct Drawn {
    segments: usize,
    /// The shapes and their points outside of markers, for the markers set
    /// further up.
    shapes: usize,
    points: usize,
}

impl Drawn {
    fn add(&mut self, other: Drawn) {
        self.segments = self.segments.saturating_add(other.segments);
        self.shapes = self.shapes.saturating_add(other.shapes);
        self.points = self.points.saturating_add(other.points);
    }
}

/// The document with what its references name.
struct Refs<'a, 'input> {
    root: Node<'a, 'input>,
    nodes: usize,
    ids: HashMap<&'a str, Node<'a, 'input>>,
    markers: HashMap<&'a str, Vec<Node<'a, 'input>>>,
    /// The text of all style sheets.
    sheets: String,
}

impl<'a, 'input> Refs<'a, 'input> {
    fn new(xml: &'a Document<'input>) -> Self {
        let mut refs = Self {
            root: xml.root(),
            nodes: 0,
            ids: HashMap::new(),
            markers: HashMap::new(),
            sheets: String::new(),
        };
        for node in xml.descendants() {
            refs.nodes += 1;
            if let Some(id) = node.attribute("id") {
                refs.ids.entry(id).or_insert(node);
            }
            if svg_name(node) == Some("marker") {
                for id in attributes(node, "id") {
                    refs.markers.entry(id.value()).or_default().push(node);
                }
            }
            if node.is_element() && node.tag_name().name() == "style" {
                refs.sheets.extend(node.children().filter_map(|c| c.text()));
                refs.sheets.push('}');
            }
        }
        refs
    }

    /// The elements that `node` copies when it is a `name` (`use` or
    /// `tref`). For `use` the `href` without a prefix wins, as in usvg.
    fn copied(&self, node: Node<'a, 'input>, name: &str) -> Vec<Node<'a, 'input>> {
        if svg_name(node) != Some(name) {
            return Vec::new();
        }
        let plain = attributes(node, "href").any(|a| a.namespace().is_none());
        attributes(node, "href")
            .filter(|a| name != "use" || !plain || a.namespace().is_none())
            .filter_map(|a| IRI::from_str(a.value()).ok())
            .filter_map(|iri| self.ids.get(iri.0).copied())
            .collect()
    }

    /// The markers `node` sets for the shapes in it, each with whether it
    /// goes on every point. A style sheet counts for the whole document.
    fn markers_of(&self, node: Node<'a, 'input>) -> Vec<(Node<'a, 'input>, bool)> {
        let mut out = Vec::new();
        if self.markers.is_empty() {
            return out;
        }
        let mut find = |css: &str, on_points: bool| {
            for part in css.split("url").skip(1) {
                let id = part.split(')').next().unwrap_or_default();
                let id = FuncIRI::from_str(&format!("url{id})")).map(|i| i.0.to_owned());
                let named = id.ok().and_then(|id| self.markers.get(id.as_str()));
                out.extend(named.into_iter().flatten().map(|m| (*m, on_points)));
            }
        };
        for (name, on_points) in [
            ("marker-start", false),
            ("marker-mid", true),
            ("marker-end", false),
        ] {
            attributes(node, name).for_each(|a| find(a.value(), on_points));
        }
        let mut find_css = |css: &str| {
            // A comment can hold a `;`, so such a text is taken as a whole.
            let ends: &[char] = if css.contains("/*") {
                &[]
            } else {
                &[';', '{', '}']
            };
            for part in css.split(ends).filter(|p| p.contains("marker")) {
                let ends_only = !ends.is_empty()
                    && (part.contains("marker-start") || part.contains("marker-end"));
                find(part, !ends_only);
            }
        };
        attributes(node, "style").for_each(|a| find_css(a.value()));
        if node == self.root {
            find_css(&self.sheets);
        }
        out
    }

    /// Goes through the document without recursion and gives `each` a node
    /// when its children and all that `named` gives for it are done, with
    /// the results so far by node id. A node that names itself through
    /// others finds a default there; usvg drops or refuses it.
    fn fold<T: Default + Clone>(
        &self,
        named: impl Fn(Node<'a, 'input>) -> Vec<Node<'a, 'input>>,
        mut each: impl FnMut(Node<'a, 'input>, &[T]) -> Result<T, ImportError>,
    ) -> Result<T, ImportError> {
        let mut done = vec![T::default(); self.nodes];
        let mut seen = vec![false; self.nodes];
        let mut stack = vec![(self.root, false)];
        while let Some((node, inner_done)) = stack.pop() {
            let at = node.id().get_usize();
            if inner_done {
                done[at] = each(node, &done)?;
            } else if !std::mem::replace(&mut seen[at], true) {
                stack.push((node, true));
                stack.extend(node.children().chain(named(node)).map(|n| (n, false)));
            }
        }
        Ok(std::mem::take(&mut done[self.root.id().get_usize()]))
    }
}

/// The lines and curves the document draws, as [`MAX_SEGMENTS`] counts
/// them. More than `max` is an error, and so is an arc that would become
/// too many curves.
pub(super) fn drawn_segments(xml: &Document, max: usize) -> Result<usize, ImportError> {
    let refs = Refs::new(xml);
    let used = |node| refs.copied(node, "use");
    let levels = refs.fold(used, |node, done: &[usize]| {
        let inner = node.children().chain(used(node));
        Ok(1 + inner.map(|n| done[n.id().get_usize()]).max().unwrap_or(0))
    })?;
    let sizes = Sizes::new(xml, &refs.sheets, levels);
    let letters = letter_segments(xml);

    let named = |node| {
        let markers = refs.markers_of(node).into_iter().map(|(m, _)| m);
        used(node).into_iter().chain(markers).collect::<Vec<_>>()
    };
    let drawn = refs.fold(named, |node, done: &[Drawn]| {
        let own = own_segments(node, &sizes)?;
        let is_shape = own > 0 && svg_name(node) != Some("textPath");
        let mut drawn = Drawn {
            segments: own,
            shapes: usize::from(is_shape),
            points: if is_shape { own } else { 0 },
        };
        for inner in node.children().chain(used(node)) {
            let mut d = done[inner.id().get_usize()];
            if svg_name(inner) == Some("marker") {
                (d.shapes, d.points) = (0, 0);
            }
            drawn.add(d);
        }
        let mut text = 0;
        if svg_name(node) == Some("text") {
            text = letters[node.id().get_usize()];
        }
        for target in refs.copied(node, "tref") {
            text += letters[target.id().get_usize()];
        }
        drawn.segments = drawn.segments.saturating_add(text);
        let on = drawn;
        for (marker, on_points) in refs.markers_of(node) {
            let times = if on_points { on.points } else { on.shapes };
            let one = done[marker.id().get_usize()].segments;
            drawn.segments = drawn.segments.saturating_add(times.saturating_mul(one));
        }
        if drawn.segments > max {
            return Err(ImportError::TooManySegments);
        }
        Ok(drawn)
    })?;
    Ok(drawn.segments)
}

/// What the text in each node counts as, by node id. White space draws
/// nothing, but takes time.
fn letter_segments(xml: &Document) -> Vec<usize> {
    let nodes: Vec<_> = xml.descendants().collect();
    let mut out = vec![0usize; nodes.len()];
    // Children come after their parent.
    for node in nodes.iter().rev() {
        let at = node.id().get_usize();
        if node.is_text() {
            let text = node.text().unwrap_or_default();
            let count = |c: char| {
                if c.is_whitespace() {
                    1
                } else {
                    LETTER_SEGMENTS
                }
            };
            out[at] = text.chars().map(count).sum();
        }
        if let Some(parent) = node.parent() {
            out[parent.id().get_usize()] += out[at];
        }
    }
    out
}

/// The lines and curves of `node` alone.
fn own_segments(node: Node, sizes: &Sizes) -> Result<usize, ImportError> {
    let px = |name| sizes.px(node, name);
    let radius = || px("rx").max(px("ry"));
    match svg_name(node) {
        Some("path" | "textPath") => {
            let mut n = 0;
            for a in path_data(node) {
                n += path_segments(a.value())?;
            }
            Ok(n)
        }
        Some("polyline" | "polygon") => Ok(attributes(node, "points")
            .map(|a| PointsParser::from(a.value()).count())
            .sum()),
        Some("line") => Ok(2),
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

/// The most the relative units in a document can stand for, in px. Only to
/// tell a sane size from one that is not: nobody needs the exact one.
struct Sizes {
    font: f64,
    viewport: f64,
}

impl Sizes {
    /// For a document with the style sheets `sheets` that is `levels` deep
    /// with all its copies.
    fn new(xml: &Document, sheets: &str, levels: usize) -> Self {
        // The largest plain size, and the most one level can make it grow.
        // usvg starts with 12 px.
        let (mut plain, mut grow) = (12.0f64, 1.0f64);
        let mut css = |text: &str| {
            if !text.contains("font") {
                return;
            }
            // "large", "larger" and so on: three steps of 1.2 at most.
            if text.contains("large") {
                grow = grow.max(1.728);
            }
            for l in lengths(text) {
                match l.unit {
                    LengthUnit::Em | LengthUnit::Ex => grow = grow.max(l.number),
                    LengthUnit::Percent => grow = grow.max(l.number / 100.0),
                    _ => plain = plain.max(plain_px(l)),
                }
            }
        };
        css(sheets);
        for node in xml.descendants() {
            attributes(node, "style").for_each(|a| css(a.value()));
            attributes(node, "font-size").for_each(|a| css(&format!("font {}", a.value())));
        }
        let levels = i32::try_from(levels).unwrap_or(i32::MAX);
        let mut sizes = Self {
            font: plain * grow.powi(levels),
            viewport: 100.0,
        };

        // The same for the viewport; usvg's page has 100 px when the file
        // names no size.
        let (mut plain, mut grow) = (100.0f64, 1.0f64);
        for node in xml.descendants().filter(Node::is_element) {
            for a in attributes(node, "viewBox") {
                if let Ok(v) = ViewBox::from_str(a.value()) {
                    plain = plain.max(v.w).max(v.h);
                }
            }
            if matches!(svg_name(node), Some("svg" | "symbol" | "use")) {
                for a in attributes(node, "width").chain(attributes(node, "height")) {
                    match Length::from_str(a.value()) {
                        Ok(l) if l.unit == LengthUnit::Percent => grow = grow.max(l.number / 100.0),
                        Ok(l) => plain = plain.max(sizes.length_px(l)),
                        Err(_) => {}
                    }
                }
            }
        }
        sizes.viewport = plain * grow.powi(levels);
        sizes
    }

    fn length_px(&self, l: Length) -> f64 {
        // Keeps zero times a size without end from being no number.
        if l.number <= 0.0 {
            return 0.0;
        }
        match l.unit {
            LengthUnit::Percent => l.number / 100.0 * self.viewport,
            LengthUnit::Em | LengthUnit::Ex => l.number * self.font,
            _ => plain_px(l),
        }
    }

    /// The largest length `name` of `node`.
    fn px(&self, node: Node, name: &str) -> f64 {
        attributes(node, name)
            .filter_map(|a| Length::from_str(a.value()).ok())
            .map(|l| self.length_px(l))
            .fold(0.0, f64::max)
    }
}

/// A length that is not relative, in px; at least that much for other
/// units.
fn plain_px(l: Length) -> f64 {
    match l.unit {
        LengthUnit::None | LengthUnit::Px => l.number,
        _ => l.number * 96.0,
    }
}

/// Every number in the style text `css` with its unit. Names and colours
/// (`h1`, `#1e90ff`) are left out.
fn lengths(css: &str) -> impl Iterator<Item = Length> + '_ {
    let bytes = css.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() {
            let start = at;
            if is_name(bytes[at]) || bytes[at] == b'.' {
                // The whole word, its sign and its digits after the point.
                while at < bytes.len()
                    && (is_name(bytes[at]) || matches!(bytes[at], b'.' | b'+' | b'-' | b'%'))
                {
                    at += 1;
                }
                let word = &css[start..at];
                let named = start > 0 && matches!(bytes[start - 1], b'#');
                if !named
                    && word.starts_with(|c: char| c.is_ascii_digit() || c == '.')
                    && let Some(Ok(l)) = LengthListParser::from(word).next()
                {
                    return Some(l);
                }
            } else {
                at += 1;
            }
        }
        None
    })
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}
