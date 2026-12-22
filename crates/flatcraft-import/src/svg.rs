//! SVG import: paths in millimetres, y down (same as the mat).

mod guard;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::geometry::{Cap, CutPath, FillRule, Join, Paint, StrokeInfo};
use flatcraft_core::line_style::LineStyle;
use flatcraft_core::units::px_to_mm;
use kurbo::{BezPath, Point, Rect};
use usvg::roxmltree;
use usvg::tiny_skia_path::{PathSegment, Transform};

use crate::{ImportError, ImportWarning};

pub use guard::{MAX_ARC_CURVES, MAX_SEGMENTS};

/// Largest accepted input, compressed or decompressed.
pub(crate) const MAX_INPUT_BYTES: usize = 50 * 1024 * 1024;

/// The stack of an import, in bytes. usvg walks groups, clips and patterns
/// by recursion, and the depth it allows needs more than the 2 MB a thread
/// has. Only what is used takes memory.
const STACK_BYTES: usize = 256 * 1024 * 1024;

/// Result of an SVG import.
#[derive(Debug, Clone)]
pub struct SvgImport {
    pub paths: Vec<CutPath>,
    /// The dash pattern of each path, in the same order as `paths`:
    /// `None` for a solid stroke, no stroke, or a pattern FlatCraft cannot
    /// cut (counted in `DashesUnusable`).
    pub dashes: Vec<Option<FileDash>>,
    /// `ClipOrMaskIgnored` counts groups with a mask or with a clip path that
    /// cuts something, not shapes. A clip that holds its whole group is not
    /// counted.
    pub warnings: Vec<ImportWarning>,
    /// The SVG page (its width and height) in the same mm coordinates as
    /// `paths`. The viewBox is already applied, so it starts at (0, 0).
    pub page_frame_mm: Rect,
}

/// Returns the plain SVG bytes. Gzip input is decompressed here with a hard
/// cap, because usvg would read it unbounded. Every gzip member is read, as
/// `gunzip` does.
fn plain_bytes(bytes: &[u8], cap: usize) -> Result<std::borrow::Cow<'_, [u8]>, ImportError> {
    use std::io::Read;
    if bytes.len() > cap {
        return Err(ImportError::TooLarge);
    }
    if !bytes.starts_with(&[0x1f, 0x8b]) {
        return Ok(bytes.into());
    }
    let mut out = Vec::new();
    flate2::read::MultiGzDecoder::new(bytes)
        .take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| ImportError::Parse(format!("invalid gzip data: {e}")))?;
    if out.len() > cap {
        return Err(ImportError::UnpacksTooLarge);
    }
    Ok(out.into())
}

/// The dash pattern of a stroke in the file, in mm of the imported paths:
/// dash, gap, dash, gap, ... (an even number of lengths) and where along
/// the pattern the line starts.
#[derive(Debug, Clone, PartialEq)]
pub struct FileDash {
    pub pattern_mm: Vec<f64>,
    pub offset_mm: f64,
}

impl FileDash {
    /// The line style that cuts this pattern.
    pub fn style(&self) -> LineStyle {
        LineStyle::Dashed {
            pattern_mm: self.pattern_mm.clone(),
            offset_mm: self.offset_mm,
        }
    }
}

#[derive(Default)]
struct Walk {
    paths: Vec<CutPath>,
    dashes: Vec<Option<FileDash>>,
    clips: usize,
    images: usize,
    /// Dashed paths whose pattern cannot be cut.
    unusable: usize,
}

/// Imports an SVG. Every visible path (fill and stroke alike) becomes a
/// `CutPath` in millimetres, in document order, with its fill rule and
/// stroke in `paint`. Paths with neither fill nor stroke are skipped. Text is used as outlines, so
/// `fonts` must hold the fonts the document needs.
pub fn import_svg(
    bytes: &[u8],
    fonts: Arc<usvg::fontdb::Database>,
) -> Result<SvgImport, ImportError> {
    import_svg_capped(bytes, fonts, MAX_INPUT_BYTES)
}

/// The fonts of the import, noting when text asked for a font that no
/// installed one matches (usvg then drops that text without a word).
struct MissingFont {
    fonts: usvg::FontdbResolver,
    missed: std::sync::atomic::AtomicBool,
}

impl usvg::FontResolver for MissingFont {
    fn select_font(&self, font: &usvg::Font) -> Option<usvg::FontKey> {
        let key = self.fonts.select_font(font);
        if key.is_none() {
            self.missed
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        key
    }

    fn select_fallback(
        &self,
        c: char,
        font: &usvg::Font,
        used: &[usvg::FontKey],
    ) -> Option<usvg::FontKey> {
        self.fonts.select_fallback(c, font, used)
    }

    fn load(&self, key: usvg::FontKey) -> Option<usvg::FontData> {
        self.fonts.load(key)
    }
}

/// What an SVG and the SVG pictures in it may still use.
#[derive(Default)]
struct Budget {
    segments: usize,
    /// Bytes of SVG pictures, unpacked.
    picture_bytes: usize,
    /// The size of each picture read so far, by its data; `None` for one
    /// usvg cannot read. A picture that is placed often counts once.
    pictures: HashMap<Arc<Vec<u8>>, Option<usvg::Size>>,
    /// Whether a picture was refused. usvg only skips it, so it waits here.
    refused: bool,
}

fn lock(budget: &Mutex<Budget>) -> std::sync::MutexGuard<'_, Budget> {
    budget.lock().unwrap_or_else(PoisonError::into_inner)
}

fn parse_error(e: usvg::Error) -> ImportError {
    ImportError::Parse(e.to_string())
}

fn parse_xml(text: &str) -> Result<roxmltree::Document<'_>, ImportError> {
    // As usvg does it.
    let opt = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    roxmltree::Document::parse_with_options(text, opt).map_err(|e| parse_error(e.into()))
}

/// The usvg tree of a plain SVG. The one way into usvg: [`guard`] checks
/// every document first, the pictures in it included.
fn read_tree(
    bytes: &[u8],
    resolvers: &usvg::Resolvers,
    budget: &Mutex<Budget>,
) -> Result<usvg::Tree, ImportError> {
    let text = std::str::from_utf8(bytes).map_err(|_| parse_error(usvg::Error::NotAnUtf8Str))?;
    let mut xml = parse_xml(text)?;
    let clean = guard::without_extra_closes(text, &xml);
    if let Some(clean) = &clean {
        xml = parse_xml(clean)?;
        if guard::without_extra_closes(clean, &xml).is_some() {
            return Err(ImportError::Parse(
                "a path in it is closed too many times".into(),
            ));
        }
    }
    guard::check_text_depth(&xml).map_err(|e| parse_error(e.into()))?;
    let left = lock(budget).segments;
    let used = guard::drawn_segments(&xml, left)?;
    lock(budget).segments = left - used;
    usvg::Tree::from_xmltree(&xml, &usvg::Options::default(), resolvers).map_err(parse_error)
}

/// An SVG picture in the file (`<image href="data:...">`). It is never cut,
/// but its size counts, so usvg reads it once; what is kept of it is an
/// empty page of that size.
fn read_picture(
    data: Arc<Vec<u8>>,
    resolvers: &usvg::Resolvers,
    budget: &Mutex<Budget>,
) -> Option<usvg::ImageKind> {
    let (left, known) = {
        let b = lock(budget);
        if b.refused {
            return None;
        }
        (b.picture_bytes, b.pictures.get(&data).copied())
    };
    let size = match known {
        Some(size) => size,
        None => {
            let tree = plain_bytes(&data, left).and_then(|bytes| {
                lock(budget).picture_bytes = left - bytes.len();
                read_tree(&bytes, resolvers, budget)
            });
            let size = match tree {
                Ok(tree) => Some(tree.size()),
                // usvg skips a picture it cannot read.
                Err(ImportError::Parse(_)) => None,
                Err(_) => {
                    lock(budget).refused = true;
                    return None;
                }
            };
            lock(budget).pictures.insert(data, size);
            size
        }
    }?;
    let page = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}"/>"#,
        size.width(),
        size.height()
    );
    usvg::Tree::from_str(&page, &usvg::Options::default(), resolvers)
        .ok()
        .map(usvg::ImageKind::SVG)
}

/// Whether usvg would read the data of a picture as SVG: by its type, or
/// for plain text when it looks like one.
fn is_svg_picture(mime: &str, data: &[u8]) -> bool {
    match mime {
        "image/svg+xml" => true,
        "text/plain" => {
            let text = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
            data.starts_with(&[0x1f, 0x8b]) || text.trim_ascii_start().starts_with(b"<")
        }
        _ => false,
    }
}

pub(crate) fn import_svg_capped(
    bytes: &[u8],
    fonts: Arc<usvg::fontdb::Database>,
    cap: usize,
) -> Result<SvgImport, ImportError> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("svg-import".into())
            .stack_size(STACK_BYTES)
            .spawn_scoped(s, || import_here(bytes, fonts, cap))
            .map_err(|e| ImportError::Parse(format!("there is no room to read it ({e})")))?
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn import_here(
    bytes: &[u8],
    fonts: Arc<usvg::fontdb::Database>,
    cap: usize,
) -> Result<SvgImport, ImportError> {
    let bytes = plain_bytes(bytes, cap)?;
    // usvg drops text silently when no installed font matches; count it.
    let fonts = MissingFont {
        fonts: usvg::FontdbResolver::new(move || fonts),
        missed: std::sync::atomic::AtomicBool::new(false),
    };
    let budget = Mutex::new(Budget {
        segments: MAX_SEGMENTS,
        picture_bytes: cap,
        ..Budget::default()
    });
    let other = usvg::ImageHrefResolver::default_data_resolver();
    let resolvers = usvg::Resolvers {
        font: &fonts,
        image_href: usvg::ImageHrefResolver {
            resolve_data: Box::new(|mime, data, opt, resolvers| {
                if is_svg_picture(mime, &data) {
                    read_picture(data, resolvers, &budget)
                } else {
                    other(mime, data, opt, resolvers)
                }
            }),
            // Never read files named by `<image href>`.
            resolve_string: Box::new(|_, _, _| None),
        },
    };
    let tree = read_tree(&bytes, &resolvers, &budget)?;
    if lock(&budget).refused {
        return Err(ImportError::SvgPictureTooLarge);
    }
    let missing_font = fonts.missed.load(std::sync::atomic::Ordering::Relaxed);

    let mut walk = Walk::default();
    walk_group(tree.root(), None, &mut walk);

    let mut warnings = Vec::new();
    if walk.clips > 0 {
        warnings.push(ImportWarning::ClipOrMaskIgnored { count: walk.clips });
    }
    if walk.images > 0 {
        warnings.push(ImportWarning::ImagesSkipped { count: walk.images });
    }
    if walk.unusable > 0 {
        warnings.push(ImportWarning::DashesUnusable {
            count: walk.unusable,
        });
    }
    if missing_font {
        warnings.push(ImportWarning::TextSkipped);
    }
    if walk.paths.is_empty() {
        warnings.push(ImportWarning::NoPaths);
    }
    let size = tree.size();
    let page_frame_mm = Rect::new(
        0.0,
        0.0,
        px_to_mm(f64::from(size.width())),
        px_to_mm(f64::from(size.height())),
    );
    Ok(SvgImport {
        paths: walk.paths,
        dashes: walk.dashes,
        warnings,
        page_frame_mm,
    })
}

/// Recursion depth is bounded by usvg's `max_depth`.
fn walk_group(group: &usvg::Group, label: Option<&str>, walk: &mut Walk) {
    let clip_cuts = group
        .clip_path()
        .is_some_and(|clip| !clip_cuts_nothing(clip, group));
    if clip_cuts || group.mask().is_some() {
        walk.clips += 1;
    }
    let label = if group.id().is_empty() {
        label
    } else {
        Some(group.id())
    };
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => walk_group(g, label, walk),
            usvg::Node::Path(p) => {
                if !p.is_visible() {
                    continue;
                }
                let color = color(p);
                let paint = paint(p);
                if paint.fill.is_none() && paint.stroke.is_none() {
                    continue;
                }
                let path = to_bez(p.data(), p.abs_transform());
                if !path.elements().is_empty() {
                    let dash = file_dash(p);
                    let dashed = dash.is_some();
                    let usable = dash.filter(|d| d.style().check().is_ok());
                    if dashed && usable.is_none() {
                        walk.unusable += 1;
                    }
                    walk.dashes.push(usable);
                    walk.paths.push(CutPath {
                        path,
                        color,
                        label: label.map(str::to_owned),
                        paint,
                    });
                }
            }
            usvg::Node::Text(t) => walk_group(t.flattened(), label, walk),
            usvg::Node::Image(_) => walk.images += 1,
        }
    }
}

/// Whether `clip` leaves all of `group` visible, so ignoring it changes
/// nothing (a PDF page clip, for one). That is so only when the clip is one
/// axis-aligned rectangle that holds the group's box within 1e-6, and the
/// clip's own clip passes the same test. Any other shape counts: a circle
/// around a square still cuts its corners.
fn clip_cuts_nothing(clip: &usvg::ClipPath, group: &usvg::Group) -> bool {
    // An empty group has nothing to cut.
    let Some(bbox) = group.abs_bounding_box() else {
        return true;
    };
    clip_holds(clip, group.abs_transform(), bbox)
}

/// The clip's shapes are in the user space of the clipped group: the
/// group's absolute transform, then the clip's own transform. A clip's own
/// clip is applied in the group's user space too (as resvg does).
fn clip_holds(clip: &usvg::ClipPath, base: Transform, bbox: usvg::Rect) -> bool {
    const EPS: f64 = 1e-6;
    let mut paths = Vec::new();
    if !clip_paths(clip.root(), &mut paths) {
        return false;
    }
    let [path] = paths[..] else {
        return false;
    };
    let ts = base
        .pre_concat(clip.transform())
        .pre_concat(path.abs_transform());
    let Some(rect) = axis_aligned_rect(path.data(), ts) else {
        return false;
    };
    let holds = rect.x0 <= f64::from(bbox.left()) + EPS
        && rect.y0 <= f64::from(bbox.top()) + EPS
        && rect.x1 >= f64::from(bbox.right()) - EPS
        && rect.y1 >= f64::from(bbox.bottom()) - EPS;
    holds
        && clip
            .clip_path()
            .is_none_or(|inner| clip_holds(inner, base, bbox))
}

/// Collects the paths of a clip. `false` when it holds anything that is not
/// a plain path (text, a clipped or masked group).
fn clip_paths<'a>(group: &'a usvg::Group, out: &mut Vec<&'a usvg::Path>) -> bool {
    group.children().iter().all(|node| match node {
        usvg::Node::Path(p) => {
            out.push(p);
            true
        }
        usvg::Node::Group(g) => g.clip_path().is_none() && g.mask().is_none() && clip_paths(g, out),
        usvg::Node::Text(_) | usvg::Node::Image(_) => false,
    })
}

/// The rectangle a path draws after `ts`, when it is one axis-aligned
/// rectangle made of straight lines (in canvas px).
fn axis_aligned_rect(path: &usvg::tiny_skia_path::Path, ts: Transform) -> Option<Rect> {
    const EPS: f64 = 1e-6;
    let mut pts: Vec<Point> = Vec::with_capacity(5);
    for (i, seg) in path.segments().enumerate() {
        match seg {
            PathSegment::MoveTo(p) if i == 0 => pts.push(map(p, ts)),
            PathSegment::LineTo(p) => pts.push(map(p, ts)),
            PathSegment::Close => {}
            _ => return None,
        }
    }
    // A closing line back to the start adds nothing.
    if pts.len() == 5 && pts[0].distance(pts[4]) <= EPS {
        pts.pop();
    }
    if pts.len() != 4 {
        return None;
    }
    let rect = pts
        .iter()
        .skip(1)
        .fold(Rect::from_points(pts[0], pts[0]), |r, &p| r.union_pt(p));
    let near = |a: f64, b: f64| (a - b).abs() <= EPS;
    let corner = |p: Point| {
        (near(p.x, rect.x0) || near(p.x, rect.x1)) && (near(p.y, rect.y0) || near(p.y, rect.y1))
    };
    // Every point a corner, and every side along x or along y.
    let sides_straight = (0..4).all(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        near(a.x, b.x) != near(a.y, b.y)
    });
    (pts.iter().all(|&p| corner(p)) && sides_straight).then_some(rect)
}

fn map(p: usvg::tiny_skia_path::Point, ts: Transform) -> Point {
    let mut p = p;
    ts.map_point(&mut p);
    Point::new(f64::from(p.x), f64::from(p.y))
}

/// True when a fill can be seen: its opacity is not 0, and neither is that
/// of every stop of its gradient.
fn is_seen(fill: &usvg::Fill) -> bool {
    let any = |stops: &[usvg::Stop]| stops.iter().any(|s| s.opacity().get() > 0.0);
    fill.opacity().get() > 0.0
        && match fill.paint() {
            usvg::Paint::LinearGradient(g) => any(g.stops()),
            usvg::Paint::RadialGradient(g) => any(g.stops()),
            usvg::Paint::Color(_) | usvg::Paint::Pattern(_) => true,
        }
}

/// The one colour a usvg path shows: its fill's, or its stroke's when it
/// has no fill or one nobody sees ([`is_seen`]). `None` when that paint is
/// a gradient or a pattern.
fn color(p: &usvg::Path) -> Option<[u8; 3]> {
    let fill = p.fill().filter(|f| is_seen(f));
    let paint = fill
        .map(|f| f.paint())
        .or_else(|| p.stroke().map(|s| s.paint()))?;
    match paint {
        usvg::Paint::Color(c) => Some([c.red, c.green, c.blue]),
        _ => None,
    }
}

/// Fill rule and stroke of a usvg path. The stroke width is converted to
/// mm in the path's final coordinates (scaled by `sqrt(|det|)` of its
/// absolute transform).
fn paint(p: &usvg::Path) -> Paint {
    let fill = p.fill().map(|f| match f.rule() {
        usvg::FillRule::NonZero => FillRule::NonZero,
        usvg::FillRule::EvenOdd => FillRule::EvenOdd,
    });
    let stroke = p.stroke().map(|s| {
        let ts = p.abs_transform();
        let det = f64::from(ts.sx) * f64::from(ts.sy) - f64::from(ts.kx) * f64::from(ts.ky);
        let width_px = f64::from(s.width().get()) * det.abs().sqrt();
        let limit = f64::from(s.miterlimit().get());
        StrokeInfo {
            width_mm: px_to_mm(width_px),
            join: match s.linejoin() {
                // kurbo has no clipped miter; the plain miter is closest.
                usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => Join::Miter { limit },
                usvg::LineJoin::Round => Join::Round,
                usvg::LineJoin::Bevel => Join::Bevel,
            },
            cap: match s.linecap() {
                usvg::LineCap::Butt => Cap::Butt,
                usvg::LineCap::Round => Cap::Round,
                usvg::LineCap::Square => Cap::Square,
            },
        }
    });
    Paint { fill, stroke }
}

/// The dash pattern of `p`'s stroke in mm, scaled like its width; an odd
/// list is repeated to an even one, as SVG draws it. `None` for a solid
/// stroke or none.
fn file_dash(p: &usvg::Path) -> Option<FileDash> {
    let s = p.stroke()?;
    let list = s.dasharray()?;
    let ts = p.abs_transform();
    let det = f64::from(ts.sx) * f64::from(ts.sy) - f64::from(ts.kx) * f64::from(ts.ky);
    let mm = |v: f32| px_to_mm(f64::from(v) * det.abs().sqrt());
    let mut pattern_mm: Vec<f64> = list.iter().map(|&v| mm(v)).collect();
    if !pattern_mm.len().is_multiple_of(2) {
        pattern_mm.extend_from_within(..);
    }
    Some(FileDash {
        pattern_mm,
        offset_mm: mm(s.dashoffset()),
    })
}

fn to_bez(path: &usvg::tiny_skia_path::Path, ts: Transform) -> BezPath {
    let pt = |p: usvg::tiny_skia_path::Point| {
        let mut p = p;
        ts.map_point(&mut p);
        Point::new(px_to_mm(f64::from(p.x)), px_to_mm(f64::from(p.y)))
    };
    let mut out = BezPath::new();
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => out.move_to(pt(p)),
            PathSegment::LineTo(p) => out.line_to(pt(p)),
            PathSegment::QuadTo(a, b) => out.quad_to(pt(a), pt(b)),
            PathSegment::CubicTo(a, b, c) => out.curve_to(pt(a), pt(b), pt(c)),
            PathSegment::Close => out.close_path(),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn svgz_bomb_is_refused() {
        let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        e.write_all(&vec![b' '; 3 * 1024 * 1024]).unwrap();
        let gz = e.finish().unwrap();
        let r = import_svg_capped(&gz, Arc::new(usvg::fontdb::Database::new()), 1024 * 1024);
        assert!(matches!(r, Err(ImportError::UnpacksTooLarge)), "{r:?}");
    }

    #[test]
    fn an_unpacked_svgz_over_the_limit_says_so() {
        assert_eq!(
            ImportError::UnpacksTooLarge.to_string(),
            "The file unpacks to more than 50 MB."
        );
    }
}
