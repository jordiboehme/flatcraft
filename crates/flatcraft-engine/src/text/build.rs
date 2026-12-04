//! Builds a text object: lays out its words, unites the letters into
//! clean rings, writes `text.svg` and reads the geometry back from it, as
//! an open would.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use flatcraft_core::document::{CutMode, Object, Source, StrokeMode};
use flatcraft_core::geometry::bounds;
use flatcraft_core::text::{Align, Draw, Text, Trim};
use flatcraft_import::text::layout::{
    Layout, Settings, cap_units, glyph_outline, layout, pitch, placed_outline,
};
use flatcraft_import::text::library::{Face, FaceKey};
use flatcraft_import::text::single_line::{fold, is_single_line};
use i_overlay::core::overlay_rule::OverlayRule;
use kurbo::{BezPath, PathEl, Point, Rect, Vec2};

use super::centre::{GlyphLine, centre_line};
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
/// always cut along their middle. A single-line face gives its folded
/// strokes, drawn once, whatever `t.draw` says. Centre line draws every
/// other letter along the middle of its strokes, or around its edge when
/// it is too bold. A new Draw as sets the cut mode: All lines for Centre
/// line, Object outlines for Outline.
pub fn build(o: &mut Object, mut t: Text, face: &Face) -> Result<Built, String> {
    let single_line = face_is_single_line(face);
    let (rings, lines, missing_chars, wide_letters) = text_paths(face, &t, single_line);
    let built = Built {
        missing_chars,
        wide_letters,
        single_line,
        has_paths: !rings.is_empty() || !lines.is_empty(),
    };
    t.missing_chars = built.missing_chars.clone();
    t.wide_letters = built.wide_letters;
    t.single_line = built.single_line;
    if o.text.as_ref().map(|old| old.draw) != Some(t.draw) {
        o.cut.mode = match t.draw {
            Draw::CentreLine => CutMode::AllLines,
            Draw::Outline => CutMode::ObjectOutlines,
        };
    }
    place(o, t, rings, lines)?;
    Ok(built)
}

/// Makes `rings` and `lines` (the layout's mm) the geometry and the
/// `text.svg` source of `o`, with `t` stored: a page 1 mm around the ink,
/// read back as an open would. The alignment point of the first baseline
/// stays where it was on the mat.
pub(crate) fn place(
    o: &mut Object,
    mut t: Text,
    mut rings: Vec<Contour>,
    mut lines: Vec<Contour>,
) -> Result<(), String> {
    let anchor = anchor_on_mat(o);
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
    for ring in rings.iter_mut().chain(lines.iter_mut()) {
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

    t.baseline = [-origin.x, -origin.y];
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
    Ok(())
}

thread_local! {
    static SINGLE_LINE: RefCell<HashMap<FaceKey, bool>> = RefCell::default();
}

/// [`is_single_line`] of `face`, asked once per face and thread.
pub(crate) fn face_is_single_line(face: &Face) -> bool {
    if let Some(known) = SINGLE_LINE.with(|c| c.borrow().get(&face.key).copied()) {
        return known;
    }
    let answer = is_single_line(face);
    SINGLE_LINE.with(|c| c.borrow_mut().insert(face.key, answer));
    answer
}

/// The rings and open lines of every line of `t`, in the layout's mm, the
/// characters the font has no letter for, each once, in order of first
/// use, and how many letters are too bold for a centre line. Each line is laid out on its own (as the whole text would lay it
/// out: lines never touch each other's shaping) and placed at its
/// baseline.
fn text_paths(
    face: &Face,
    t: &Text,
    single_line: bool,
) -> (Vec<Contour>, Vec<Contour>, Vec<char>, u32) {
    let pitch = pitch(face, t.size_mm, t.line_spacing);
    let mut rings = Vec::new();
    let mut lines = Vec::new();
    let mut missing: Vec<char> = Vec::new();
    let mut wide = 0;
    for (index, words) in t.string.split('\n').enumerate() {
        let shaped = shaped_line(face, t, words, single_line);
        let dy = index as f64 * pitch;
        let down = |c: &Contour| c.iter().map(|p| [p[0], p[1] + dy]).collect::<Contour>();
        rings.extend(shaped.rings.iter().map(down));
        lines.extend(shaped.lines.iter().map(down));
        wide += shaped.wide;
        for c in &shaped.missing {
            if !missing.contains(c) {
                missing.push(*c);
            }
        }
    }
    (rings, lines, missing, wide)
}

/// One line laid out on its own, its baseline at y = 0.
struct LineShape {
    rings: Vec<Contour>,
    /// Open polylines, and closed loops with their first point repeated.
    lines: Vec<Contour>,
    missing: Vec<char>,
    /// Letters too bold for a centre line, drawn around their edge.
    wide: u32,
}

/// What a line's shape depends on.
#[derive(Clone, PartialEq, Eq, Hash)]
struct LineKey {
    face: FaceKey,
    coords: Vec<(String, u32)>,
    words: String,
    size_mm: u64,
    letter_spacing_mm: u64,
    align: u8,
    draw: u8,
    join_letters: bool,
    trim: Option<u64>,
}

impl LineKey {
    fn new(face: &Face, t: &Text, words: &str) -> Self {
        Self {
            face: face.key,
            coords: t
                .font
                .coords
                .iter()
                .map(|c| (c.axis.clone(), c.value.to_bits()))
                .collect(),
            words: words.to_owned(),
            size_mm: t.size_mm.to_bits(),
            letter_spacing_mm: t.letter_spacing_mm.to_bits(),
            align: match t.align {
                Align::Left => 0,
                Align::Centre => 1,
                Align::Right => 2,
            },
            draw: match t.draw {
                Draw::Outline => 0,
                Draw::CentreLine => 1,
            },
            join_letters: t.join_letters,
            trim: match t.trim {
                Trim::Auto => None,
                Trim::Percent(p) => Some(p.to_bits()),
            },
        }
    }
}

/// How many lines the cache keeps.
const LINE_CACHE: usize = 256;

/// The lines laid out lately, with the tick of their last use. Per thread:
/// the window types on one thread, and a key then shapes one line again.
#[derive(Default)]
struct LineCache {
    lines: HashMap<LineKey, (Rc<LineShape>, u64)>,
    tick: u64,
}

impl LineCache {
    fn get(&mut self, key: &LineKey) -> Option<Rc<LineShape>> {
        self.tick += 1;
        let tick = self.tick;
        self.lines.get_mut(key).map(|(shape, used)| {
            *used = tick;
            shape.clone()
        })
    }

    fn put(&mut self, key: LineKey, shape: Rc<LineShape>) {
        self.tick += 1;
        self.lines.insert(key, (shape, self.tick));
        if self.lines.len() > LINE_CACHE
            && let Some(oldest) = self
                .lines
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
        {
            self.lines.remove(&oldest);
        }
    }
}

thread_local! {
    static LINES: RefCell<LineCache> = RefCell::default();
}

#[cfg(feature = "build-counters")]
thread_local! {
    static MISSES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many lines [`build`] laid out on this thread (not taken from its
/// cache). Per thread, so tests running at the same time do not count.
/// Test instrumentation: only with the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn build_cache_misses() -> u64 {
    MISSES.with(std::cell::Cell::get)
}

/// The line `words` of `t`, from the cache or laid out now.
fn shaped_line(face: &Face, t: &Text, words: &str, single_line: bool) -> Rc<LineShape> {
    let key = LineKey::new(face, t, words);
    if let Some(found) = LINES.with(|c| c.borrow_mut().get(&key)) {
        return found;
    }
    #[cfg(feature = "build-counters")]
    MISSES.with(|n| n.set(n.get() + 1));
    let l = layout(
        face,
        &Settings {
            string: words,
            size_mm: t.size_mm,
            letter_spacing_mm: t.letter_spacing_mm,
            line_spacing: t.line_spacing,
            align: t.align,
        },
    );
    let (rings, lines, wide) = if single_line {
        (Vec::new(), stroke_lines(face, &l), 0)
    } else if t.draw == Draw::CentreLine {
        centre_lines(face, &l, t.trim)
    } else {
        (outline_rings(face, &l, t.join_letters), Vec::new(), 0)
    };
    let shape = Rc::new(LineShape {
        rings,
        lines,
        missing: l.missing,
        wide,
    });
    LINES.with(|c| c.borrow_mut().put(key, shape.clone()));
    shape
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

/// The strokes of the letters of a single-line face in `l`, folded so each
/// is drawn once, in the layout's mm.
fn stroke_lines(face: &Face, l: &Layout) -> Vec<Contour> {
    let em = face.font.units_per_em();
    // Retraced parts are found within the flatten tolerance at this size.
    let tol = (FLATTEN_MM / l.scale).max(1.0);
    let mut lines = Vec::new();
    for line in &l.lines {
        for g in line.glyphs.iter().filter(|g| !g.missing) {
            let Some(path) = glyph_outline(face, g.gid) else {
                continue;
            };
            // Curves followed to FLATTEN_MM at this size, as outlines are.
            let mut flat = BezPath::new();
            kurbo::flatten(
                path.elements().iter().copied(),
                FLATTEN_MM / l.scale,
                |el| {
                    flat.push(el);
                },
            );
            for stroke in fold(&flat, em, tol) {
                lines.push(
                    stroke
                        .iter()
                        .map(|p| [g.x + p[0] * l.scale, g.y - p[1] * l.scale])
                        .collect(),
                );
            }
        }
    }
    lines
}

/// The centre lines of the letters of `l`, in the layout's mm, and the
/// rings of the letters too bold for one, with their count.
fn centre_lines(face: &Face, l: &Layout, trim: Trim) -> (Vec<Contour>, Vec<Contour>, u32) {
    let cap = cap_units(face);
    let (mut rings, mut lines, mut wide) = (Vec::new(), Vec::new(), 0);
    for line in &l.lines {
        for g in line.glyphs.iter().filter(|g| !g.missing) {
            match centre_line(face, g.gid, trim, cap) {
                GlyphLine::Lines(found) => {
                    lines.extend(found.iter().map(|stroke| {
                        stroke
                            .iter()
                            .map(|p| [g.x + p[0] * l.scale, g.y - p[1] * l.scale])
                            .collect::<Contour>()
                    }));
                }
                GlyphLine::Wide => {
                    wide += 1;
                    if let Some(path) = placed_outline(face, l, g) {
                        let mut contours = Vec::new();
                        flatten(&path, &mut contours);
                        unite(&contours, &mut rings);
                    }
                }
            }
        }
    }
    (rings, lines, wide)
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

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_import::text::library::Lookup;
    use flatcraft_import::text::testing::fixed_library;
    use kurbo::{ParamCurveNearest as _, Shape as _};

    #[test]
    fn large_single_line_text_follows_its_curves_to_a_hundredth() {
        let lib = fixed_library();
        let id = lib
            .families_now()
            .iter()
            .find(|f| f.name == "Relief SingleLine CAD")
            .map(|f| f.styles[0].id.clone())
            .expect("Relief");
        let Lookup::Found(face) = lib.try_find(&id) else {
            panic!("no Relief");
        };
        let l = layout(
            &face,
            &Settings {
                string: "O",
                size_mm: 500.0,
                letter_spacing_mm: 0.0,
                line_spacing: 1.0,
                align: Align::Left,
            },
        );
        let lines = stroke_lines(&face, &l);
        assert_eq!(lines.len(), 1);
        let g = &l.lines[0].glyphs[0];
        let exact = placed_outline(&face, &l, g).expect("an outline");
        let segments: Vec<_> = exact.segments().collect();
        let off = |p: Point| {
            segments
                .iter()
                .map(|s| s.nearest(p, 1e-9).distance_sq.sqrt())
                .fold(f64::INFINITY, f64::min)
        };
        let line = &lines[0];
        let mut worst: f64 = 0.0;
        // The last line closes the font's own small gap at the top of the
        // O: it is not on the curve.
        for w in line[..line.len() - 1].windows(2) {
            let (a, b) = (Point::new(w[0][0], w[0][1]), Point::new(w[1][0], w[1][1]));
            worst = worst.max(off(a.midpoint(b)));
        }
        assert!(worst <= FLATTEN_MM * 1.05, "{worst} mm off the curve");
        // Not drawn coarser than needed either: at 500 mm the O has many points.
        assert!(line.len() > 100, "{}", line.len());
        assert!(exact.bounding_box().height() > 500.0);
    }
}
