//! The centre line of a letter: one line through the middle of each of
//! its strokes, for a pen. The outline is united first (non-zero, so the
//! overlapping contours of variable and composite letters make one
//! shape), then `flatcraft_path::skeleton` finds the middle and
//! `flatcraft_path::redraw` draws it again with straight stems, points and
//! clean joints. Built once per face, letter and trim in font units, and
//! kept.

use std::cell::RefCell;
use std::collections::HashMap;

use flatcraft_core::text::Trim;
use flatcraft_import::text::layout::glyph_outline;
use flatcraft_import::text::library::{Face, FaceKey};
use flatcraft_path::redraw::{dash, redraw, redraw_trimmed};
use flatcraft_path::skeleton::{SkeletonError, SkeletonOptions, skeleton};
use i_overlay::core::overlay_rule::OverlayRule;
use kurbo::{Affine, BezPath, Line, ParamCurveNearest as _, PathEl, Point, Rect};

use crate::cutgeom::Contour;
use crate::offset::overlay;

/// The centre line of one letter.
#[derive(Debug, Clone, PartialEq)]
pub enum GlyphLine {
    /// Open polylines, and closed loops with their first point repeated,
    /// in font units (y up). Empty for a letter without ink.
    Lines(Vec<Vec<[f64; 2]>>),
    /// Too bold for a centre line: it is drawn around its edge.
    Wide,
}

/// How many letters a cache of centre lines keeps.
const CACHE: usize = 4096;

/// The skeleton works on the letter scaled so its cap height is this many
/// millimetres: its grid and pixel sizes are made for millimetres, and the
/// result then does not depend on the font's units per em.
const NOMINAL_CAP_MM: f64 = 10.0;

/// How closely the letter's curves are followed at the nominal size, mm
/// (0.035 % of the cap height, a third of a unit in a 1000 unit font).
const FLATTEN_NOMINAL_MM: f64 = 0.0035;

/// A letter whose mean stroke is wider than this share of the cap height
/// is heavy: its strokes are short beside their width, and Auto trims
/// less, with the fourth power of the excess. Arial Black's letters are
/// 0.21 on average; Plex SemiBold and Copperplate reach 0.18 at most.
/// Fewer and shorter arms: the legs of an "A" and the stems of an "H"
/// are no longer trimmed away.
const HEAVY: f64 = 0.19;

/// A stroke may be this many mean widths wide (as half width) before the
/// letter counts as too bold.
const HALF_WIDTH_OF_MEAN: f64 = 1.5;

/// Pixels across a stroke: a letter scaled large keeps its centre line
/// on the middle of a curve to about 0.5 % of the cap height.
const PIXELS_PER_WIDTH: f64 = 32.0;

/// The note for `n` letters too bold for a centre line.
pub fn wide_note(n: u32) -> String {
    if n == 1 {
        "1 letter is too bold for a centre line and is drawn around its edge. A thinner style works better.".into()
    } else {
        format!(
            "{n} letters are too bold for a centre line and are drawn around their edge. A thinner style works better."
        )
    }
}

/// What a centre line depends on.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    face: FaceKey,
    gid: u32,
    trim: Option<u64>,
}

/// The centre lines built lately, with the tick of their last use. Per
/// thread, as the other text caches.
#[derive(Default)]
struct Cache {
    lines: HashMap<Key, (GlyphLine, u64)>,
    tick: u64,
}

thread_local! {
    static LINES: RefCell<Cache> = RefCell::default();
}

#[cfg(test)]
thread_local! {
    /// How many times [`centre_of`] ran on this thread.
    static RUNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Makes glyph `gid` of `face` too bold for a centre line, with the trim
/// Auto, on this thread from now on (until the cache lets it go): no
/// shipped or test font has such a letter. Test instrumentation: only
/// with the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn pretend_too_bold(face: &Face, gid: u32) {
    let key = Key {
        face: face.key,
        gid,
        trim: None,
    };
    LINES.with(|c| {
        let mut c = c.borrow_mut();
        c.tick += 1;
        let tick = c.tick;
        c.lines.insert(key, (GlyphLine::Wide, tick));
    });
}

/// The centre line of glyph `gid` of `face` in font units, trimmed by
/// `trim` (a percentage of `cap_units`, the face's cap height). Built
/// once per face (with its variation coordinates), glyph and trim.
pub fn centre_line(face: &Face, gid: u32, trim: Trim, cap_units: f64) -> GlyphLine {
    let key = Key {
        face: face.key,
        gid,
        trim: match trim {
            Trim::Auto => None,
            Trim::Percent(p) => Some(p.to_bits()),
        },
    };
    let found = LINES.with(|c| {
        let mut c = c.borrow_mut();
        c.tick += 1;
        let tick = c.tick;
        c.lines.get_mut(&key).map(|(line, used)| {
            *used = tick;
            line.clone()
        })
    });
    if let Some(line) = found {
        return line;
    }
    let line = match glyph_outline(face, gid) {
        Some(outline) => centre_of(&outline, trim, cap_units),
        None => GlyphLine::Lines(Vec::new()),
    };
    LINES.with(|c| {
        let mut c = c.borrow_mut();
        c.tick += 1;
        let tick = c.tick;
        c.lines.insert(key, (line.clone(), tick));
        if c.lines.len() > CACHE
            && let Some(oldest) = c
                .lines
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| *k)
        {
            c.lines.remove(&oldest);
        }
    });
    line
}

/// The centre line of the letter `outline` (font units, y up), trimmed by
/// `trim` (a percentage of `cap_units`). The work [`centre_line`] keeps.
///
/// Each piece of the letter is drawn again from its edges. When one of them
/// is better as it was, the whole letter keeps the line of its skeletons:
/// a letter is never a mix of the two, its accent included.
pub fn centre_of(outline: &BezPath, trim: Trim, cap_units: f64) -> GlyphLine {
    #[cfg(test)]
    RUNS.with(|n| n.set(n.get() + 1));
    let Some(pieces) = pieces_of(outline, trim, cap_units) else {
        return GlyphLine::Wide;
    };
    let keep = pieces.iter().any(|p| p.new.is_none());
    let lines = pieces
        .into_iter()
        .flat_map(|p| match p.new {
            Some(new) if !keep => new,
            _ => p.old,
        })
        .collect();
    GlyphLine::Lines(drawable(lines, units_per_nominal(cap_units)))
}

/// Font units per millimetre of the nominal size.
fn units_per_nominal(cap_units: f64) -> f64 {
    let cap = if cap_units.is_finite() && cap_units > 0.0 {
        cap_units
    } else {
        1000.0
    };
    cap / NOMINAL_CAP_MM
}

/// Whether every free end of `lines` lies at most `by` from the `old`
/// lines.
fn ends_stay(lines: &[Vec<[f64; 2]>], old: &[Vec<[f64; 2]>], by: f64) -> bool {
    let off = |p: [f64; 2]| {
        let p = Point::new(p[0], p[1]);
        let segments = old.iter().flat_map(|l| l.windows(2));
        segments
            .map(|w| {
                let segment = Line::new((w[0][0], w[0][1]), (w[1][0], w[1][1]));
                segment.nearest(p, 1e-9).distance_sq.sqrt()
            })
            .fold(f64::INFINITY, f64::min)
    };
    lines
        .iter()
        .filter(|l| l.first() != l.last())
        .flat_map(|l| l.first().into_iter().chain(l.last()))
        .all(|end| off(*end) <= by)
}

/// The lines of one piece of a letter, at the nominal size.
struct Piece {
    /// As its skeleton draws them.
    old: Vec<Vec<[f64; 2]>>,
    /// Drawn again; `None` when the old ones are better.
    new: Option<Vec<Vec<[f64; 2]>>>,
}

/// The pieces of the letter `outline`, `None` when it is too bold for a
/// centre line.
fn pieces_of(outline: &BezPath, trim: Trim, cap_units: f64) -> Option<Vec<Piece>> {
    // To the nominal size; [`units_per_nominal`] leads back.
    let k = 1.0 / units_per_nominal(cap_units);
    let mut contours = Vec::new();
    flatten(outline, Affine::scale(k), &mut contours);
    let shapes: Vec<Vec<Contour>> = overlay(&contours, &[], OverlayRule::Subject)
        .into_iter()
        .map(|shape| {
            shape
                .into_iter()
                .filter(|c| c.len() >= 3)
                .collect::<Vec<_>>()
        })
        .filter(|shape| !shape.is_empty())
        .collect();
    let (area, edge) = shapes.iter().flatten().fold((0.0, 0.0), |(a, e), c| {
        (a + signed_area(c), e + ring_length(c))
    });
    let mean_width = 2.0 * area.abs() / edge;
    if !(mean_width.is_finite() && mean_width > 0.0) {
        return Some(Vec::new());
    }
    let half = HALF_WIDTH_OF_MEAN * mean_width;
    let options = SkeletonOptions {
        prune_mm: match trim {
            // Spurs up to three half strokes: the corners of a blunt end
            // and the pixel noise along an edge. (`SkeletonOptions::new`
            // counts its half width, here a margin over the stroke.)
            Trim::Auto => {
                SkeletonOptions::PRUNE_HALF_WIDTHS * mean_width / 2.0
                    * (HEAVY * NOMINAL_CAP_MM / mean_width).powi(4).min(1.0)
            }
            Trim::Percent(p) => p / 100.0 * NOMINAL_CAP_MM,
        },
        extend_ends: false,
        pen: true,
        pixels_per_width: PIXELS_PER_WIDTH,
        ..SkeletonOptions::new(half)
    };
    let again = match trim {
        Trim::Auto => redraw,
        Trim::Percent(_) => redraw_trimmed,
    };
    let mut pieces = Vec::new();
    for shape in &shapes {
        let s = match skeleton(shape, &options) {
            Ok(s) => s,
            Err(SkeletonError::TooWide | SkeletonError::TooLarge) => return None,
            Err(SkeletonError::Empty | SkeletonError::Invalid) => continue,
        };
        let joined = s.joined();
        let mark = mark(shape, &joined);
        let dot = dot(shape, &joined);
        let old = dot.clone().map_or(joined, |d| vec![d]);
        let new = if let Some(line) = mark {
            Some(vec![line])
        } else if dot.is_some() || old.iter().all(|l| l.len() < 2) {
            // Nothing to draw again.
            Some(old.clone())
        } else {
            let new = again(&s, shape, mean_width).map(|s| s.joined());
            // What a person has trimmed away does not come back: no end
            // goes further than half a stroke beyond the old line.
            new.filter(|new| trim == Trim::Auto || ends_stay(new, &old, mean_width / 2.0))
        };
        pieces.push(Piece { old, new });
    }
    Some(pieces)
}

/// The line of the piece `shape` with the centre line `lines`, when it is a
/// mark that is longer than wide, as an accent or a straight comma: it is
/// smaller than half the cap height, has no hole and no branch, and its
/// outline says better how it lies than its skeleton. No trim takes a part
/// of it, so it is the same with every trim. At the nominal size.
fn mark(shape: &[Contour], lines: &[Vec<[f64; 2]>]) -> Option<Vec<[f64; 2]>> {
    let [outer] = shape else { return None };
    let around = box_of(shape);
    let open = |l: &Vec<[f64; 2]>| l.len() < 2 || l.first() != l.last();
    let simple = lines.len() <= 1 && lines.iter().all(open);
    if !simple || around.width().max(around.height()) >= NOMINAL_CAP_MM / 2.0 {
        return None;
    }
    dash(outer).map(|line| line.to_vec())
}

/// The box around `shape`.
fn box_of(shape: &[Contour]) -> Rect {
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in shape.iter().flatten() {
        (x0, y0) = (x0.min(p[0]), y0.min(p[1]));
        (x1, y1) = (x1.max(p[0]), y1.max(p[1]));
    }
    Rect::new(x0, y0, x1, y1)
}

/// Whether the letter `outline` has a piece that is better as its skeleton
/// draws it, so that the whole letter keeps that line.
#[cfg(any(test, feature = "build-counters"))]
fn kept(outline: &BezPath, trim: Trim, cap_units: f64) -> bool {
    pieces_of(outline, trim, cap_units).is_some_and(|p| p.iter().any(|p| p.new.is_none()))
}

/// Whether glyph `gid` of `face` keeps the line of its skeletons, for the
/// sheets that list those letters. Test instrumentation: only with the
/// `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn kept_old(face: &Face, gid: u32, trim: Trim, cap_units: f64) -> bool {
    glyph_outline(face, gid).is_some_and(|o| kept(&o, trim, cap_units))
}

/// The line of glyph `gid` of `face` as its skeletons draw it, as it was up
/// to 0.4.0, for the sheets that show both. Test instrumentation: only with
/// the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn skeleton_line(face: &Face, gid: u32, trim: Trim, cap_units: f64) -> GlyphLine {
    let Some(outline) = glyph_outline(face, gid) else {
        return GlyphLine::Lines(Vec::new());
    };
    match pieces_of(&outline, trim, cap_units) {
        Some(pieces) => {
            let lines = pieces.into_iter().flat_map(|p| p.old).collect();
            GlyphLine::Lines(drawable(lines, units_per_nominal(cap_units)))
        }
        None => GlyphLine::Wide,
    }
}

/// The lines with something to draw (at least two points: a line a pen
/// end shrank to one point draws nothing), scaled by `by`.
fn drawable(lines: Vec<Vec<[f64; 2]>>, by: f64) -> Vec<Vec<[f64; 2]>> {
    lines
        .into_iter()
        .filter(|l| l.len() >= 2)
        .map(|l| l.into_iter().map(|p| [p[0] * by, p[1] * by]).collect())
        .collect()
}

/// The short line a dot is drawn as, when the piece `shape` with the
/// centre line `lines` is a dot: its ink box is less than 1.5 times wider
/// than tall and smaller than half the cap height, and its centre line is
/// a point or one short line (at most half the box). The line runs
/// across the middle of the box, as long as the box is wide less one
/// stroke (the mean width of the piece), at least a tenth of the box.
/// At the nominal size.
fn dot(shape: &[Contour], lines: &[Vec<[f64; 2]>]) -> Option<Vec<[f64; 2]>> {
    let around = box_of(shape);
    let (w, h) = (around.width(), around.height());
    let long: f64 = lines.iter().map(|l| polyline_length(l)).sum();
    let is_dot = lines.len() <= 1
        && w < 1.5 * h
        && w.max(h) < NOMINAL_CAP_MM / 2.0
        && long <= w.max(h) / 2.0;
    if !is_dot {
        return None;
    }
    let (area, edge) = shape.iter().fold((0.0, 0.0), |(a, e), c| {
        (a + signed_area(c), e + ring_length(c))
    });
    let mean_width = 2.0 * area.abs() / edge;
    let len = (w - mean_width).max(0.1 * w);
    let c = around.center();
    Some(vec![[c.x - len / 2.0, c.y], [c.x + len / 2.0, c.y]])
}

/// The closed contours of `path` under `at`, flattened to
/// [`FLATTEN_NOMINAL_MM`], without a last point that repeats the first.
fn flatten(path: &BezPath, at: Affine, out: &mut Vec<Contour>) {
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
    let mut placed = path.clone();
    placed.apply_affine(at);
    let mut c: Contour = Vec::new();
    flatcraft_path::flatten::lines(
        placed.elements().iter().copied(),
        FLATTEN_NOMINAL_MM,
        |el| match el {
            PathEl::MoveTo(p) => {
                finish(&mut c, out);
                c.push([p.x, p.y]);
            }
            PathEl::LineTo(p) => c.push([p.x, p.y]),
            PathEl::ClosePath => finish(&mut c, out),
            // `flatten` gives only lines.
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        },
    );
    finish(&mut c, out);
}

fn signed_area(r: &[[f64; 2]]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

fn ring_length(r: &[[f64; 2]]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|i| {
            let (a, b) = (r[i], r[(i + 1) % n]);
            (b[0] - a[0]).hypot(b[1] - a[1])
        })
        .sum()
}

fn polyline_length(l: &[[f64; 2]]) -> f64 {
    l.windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_import::text::layout::cap_units;
    use flatcraft_import::text::library::{FontLibrary, Lookup};
    use kurbo::{ParamCurve as _, Shape as _};

    /// IBM Plex Sans SemiBold, the default font.
    fn semibold() -> Face {
        match FontLibrary::shipped().try_find(&FontLibrary::default_font()) {
            Lookup::Found(face) => face,
            other => panic!("{other:?}"),
        }
    }

    /// A bundled test face of another script.
    fn fixture(file: &str) -> Face {
        let lib = FontLibrary::fixed(vec![flatcraft_import::text::testing::fixture_font(file)]);
        let id = lib
            .families_now()
            .iter()
            .flat_map(|f| f.styles.iter())
            .find(|s| s.id.family != "IBM Plex Sans")
            .map(|s| s.id.clone())
            .expect("the fixture face");
        match lib.try_find(&id) {
            Lookup::Found(face) => face,
            other => panic!("{other:?}"),
        }
    }

    /// The leftmost and the rightmost x of a glyph's pen line with Auto.
    fn reach_of(face: &Face, c: char) -> (f64, f64, Vec<Vec<[f64; 2]>>) {
        let lines = lines_of(centre_line(face, gid(face, c), Trim::Auto, cap_units(face)));
        let xs = lines.iter().flatten().map(|p| p[0]);
        let lo = xs.clone().fold(f64::INFINITY, f64::min);
        let hi = xs.fold(f64::NEG_INFINITY, f64::max);
        (lo, hi, lines)
    }

    fn gid(face: &Face, c: char) -> u32 {
        face.font.charmap().map_unicode(c).expect("mapped").to_u32()
    }

    fn lines_of(g: GlyphLine) -> Vec<Vec<[f64; 2]>> {
        match g {
            GlyphLine::Lines(l) => l,
            GlyphLine::Wide => panic!("wide"),
        }
    }

    fn length(l: &[[f64; 2]]) -> f64 {
        l.windows(2)
            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
            .sum()
    }

    fn ink(face: &Face, c: char) -> Rect {
        glyph_outline(face, gid(face, c)).unwrap().bounding_box()
    }

    /// A closed path through `points`.
    fn ring(points: &[[f64; 2]]) -> BezPath {
        let mut p = BezPath::new();
        p.move_to((points[0][0], points[0][1]));
        for q in &points[1..] {
            p.line_to((q[0], q[1]));
        }
        p.close_path();
        p
    }

    #[test]
    fn plex_h_gives_its_strokes() {
        let face = semibold();
        let lines = lines_of(centre_line(
            &face,
            gid(&face, 'H'),
            Trim::Auto,
            cap_units(&face),
        ));
        let total: f64 = lines.iter().map(|l| length(l)).sum();
        assert!((1400.0..=1800.0).contains(&total), "{total} {lines:?}");
        for p in lines.iter().flatten() {
            assert!(
                (82.0..=637.0).contains(&p[0]) && (0.0..=698.0).contains(&p[1]),
                "{p:?}"
            );
        }
        // The stems run straight through the crossbar, on their middles.
        let xs = crossings(&face, 'H', 150.0);
        assert_eq!(xs.len(), 4, "{xs:?}");
        let stem = xs[1] - xs[0];
        let middles = [(xs[0] + xs[1]) / 2.0, (xs[2] + xs[3]) / 2.0];
        let stems: Vec<_> = lines
            .iter()
            .filter(|l| l.iter().any(|p| p[1] < 200.0) && l.iter().any(|p| p[1] > 500.0))
            .collect();
        assert_eq!(stems.len(), 2, "{lines:?}");
        for l in stems {
            let x = middles
                .iter()
                .copied()
                .min_by(|a, b| (a - l[0][0]).abs().total_cmp(&(b - l[0][0]).abs()))
                .unwrap();
            for p in l {
                assert!((p[0] - x).abs() < stem / 12.0, "{p:?} off the stem at {x}");
            }
        }
    }

    /// Where the outline of `c` crosses the height `y`, left to right.
    fn crossings(face: &Face, c: char, y: f64) -> Vec<f64> {
        let outline = glyph_outline(face, gid(face, c)).unwrap();
        let across = kurbo::Line::new((-1000.0, y), (2000.0, y));
        let mut xs: Vec<f64> = outline
            .segments()
            .flat_map(|s| {
                s.intersect_line(across)
                    .into_iter()
                    .map(move |h| s.eval(h.segment_t).x)
            })
            .collect();
        xs.sort_by(f64::total_cmp);
        xs
    }

    #[test]
    fn the_e_follows_its_middle_without_steps() {
        let face = semibold();
        let cap = cap_units(&face);
        let outline = glyph_outline(&face, gid(&face, 'e')).unwrap();
        let lines = lines_of(centre_line(&face, gid(&face, 'e'), Trim::Auto, cap));
        // The e's stroke, on its left side below the bar (about 40 to
        // 172).
        let stroke = crossings(&face, 'e', 200.0);
        let stroke = stroke[1] - stroke[0];
        assert!((100.0..160.0).contains(&stroke), "{stroke}");
        // Where branches meet: a point that is on the lines twice (or an
        // end that lies on another line's point).
        let all: Vec<[f64; 2]> = lines.iter().flatten().copied().collect();
        let meets: Vec<[f64; 2]> = all
            .iter()
            .filter(|p| all.iter().filter(|q| q == p).count() >= 2)
            .copied()
            .collect();
        // And where the line turns sharply (over 40 degrees at one
        // point): the e's right side turns into its bar there, and
        // "across" means nothing at a corner, as at a junction.
        let mut corners = meets.clone();
        for l in &lines {
            for w in l.windows(3) {
                let (u, v) = (
                    [w[1][0] - w[0][0], w[1][1] - w[0][1]],
                    [w[2][0] - w[1][0], w[2][1] - w[1][1]],
                );
                let cos = (u[0] * v[0] + u[1] * v[1]) / (u[0].hypot(u[1]) * v[0].hypot(v[1]));
                if cos < 40f64.to_radians().cos() {
                    corners.push(w[1]);
                }
            }
        }
        let near_meet = |p: [f64; 2]| {
            corners
                .iter()
                .any(|m| (m[0] - p[0]).hypot(m[1] - p[1]) < stroke / 2.0)
        };
        // How far `p` is off the middle across the line (direction `d`):
        // half the difference of the edges on either side.
        let off = |p: [f64; 2], d: [f64; 2]| -> Option<f64> {
            let len = d[0].hypot(d[1]);
            let n = [-d[1] / len, d[0] / len];
            let side = |s: f64| {
                let a = Point::new(p[0], p[1]);
                let b = Point::new(p[0] + n[0] * s * 400.0, p[1] + n[1] * s * 400.0);
                let ray = kurbo::Line::new(a, b);
                outline
                    .segments()
                    .flat_map(|seg| {
                        seg.intersect_line(ray)
                            .into_iter()
                            .map(|h| h.line_t * 400.0)
                            .collect::<Vec<_>>()
                    })
                    .fold(f64::INFINITY, f64::min)
            };
            let (a, b) = (side(1.0), side(-1.0));
            (a.is_finite() && b.is_finite()).then(|| (a - b).abs() / 2.0)
        };
        let mut worst: f64 = 0.0;
        for l in &lines {
            let n = l.len();
            for k in 0..n.saturating_sub(1) {
                let (a, b) = (l[k], l[k + 1]);
                let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
                let ends = [l[0], l[n - 1]];
                let near_end = |q: [f64; 2]| {
                    ends.iter()
                        .any(|e| (e[0] - q[0]).hypot(e[1] - q[1]) < stroke / 2.0)
                };
                // The chord's middle and its first point.
                for q in [mid, a] {
                    if near_meet(q) || near_end(q) {
                        continue;
                    }
                    if let Some(d) = off(q, [b[0] - a[0], b[1] - a[1]]) {
                        worst = worst.max(d);
                    }
                }
                // No step back and forth.
                if k + 2 < n && !near_meet(l[k + 1]) && !near_meet(l[k + 2]) {
                    let c = l[k + 2];
                    let dot = (b[0] - a[0]) * (c[0] - b[0]) + (b[1] - a[1]) * (c[1] - b[1]);
                    assert!(dot > 0.0, "a zigzag at {b:?} in {l:?}");
                }
            }
        }
        eprintln!("e: worst {worst} units off the middle");
        assert!(
            worst < 0.01 * cap,
            "{worst} units off the middle: {lines:?}"
        );
    }

    #[test]
    fn junctions_of_curved_waists_stay_on_the_strokes() {
        // Where two curves meet nearly opposite (the waist of an 8, B, 3
        // or S), the straight run through a junction is a chord of the
        // curves: the junction must stay on the middle of the strokes,
        // never slide towards an edge along it.
        let face = semibold();
        let cap = cap_units(&face);
        for c in ['8', 'B', '3', 'S', '&', 'R', 'K', 'a', 'g', 'x', 'k', 'P'] {
            let outline = glyph_outline(&face, gid(&face, c)).unwrap();
            let lines = lines_of(centre_line(&face, gid(&face, c), Trim::Auto, cap));
            // Where branches meet: a point that is on the lines twice.
            let all: Vec<[f64; 2]> = lines.iter().flatten().copied().collect();
            let meets = all
                .iter()
                .filter(|p| all.iter().filter(|q| q == p).count() >= 2);
            for p in meets {
                let q = Point::new(p[0], p[1]);
                assert!(outline.winding(q) != 0, "{c}: {p:?} is off the letter");
                let edge = outline
                    .segments()
                    .map(|s| s.nearest(q, 1e-6).distance_sq.sqrt())
                    .fold(f64::INFINITY, f64::min);
                // The narrowest chord of the letter through the junction:
                // on the middle, the edge is half of it away.
                let narrowest = (0..180)
                    .map(|k| {
                        let a = f64::from(k).to_radians();
                        let d = kurbo::Vec2::new(a.cos(), a.sin()) * 2000.0;
                        let hit = |to: Point| {
                            outline
                                .segments()
                                .flat_map(|s| s.intersect_line(kurbo::Line::new(q, to)))
                                .map(|h| h.line_t * 2000.0)
                                .fold(f64::INFINITY, f64::min)
                        };
                        hit(q + d) + hit(q - d)
                    })
                    .fold(f64::INFINITY, f64::min);
                // Plex SemiBold: 0.36 at the worst (the link of the g).
                assert!(
                    edge > 0.3 * narrowest,
                    "{c}: a junction at {p:?} is {edge} from the edge of a {narrowest} stroke"
                );
            }
        }
    }

    #[test]
    fn a_sans_l_bends_into_its_foot() {
        // Plex's "l": a stem 128 wide (x 74 to 202) whose bottom left is
        // a round corner, with a foot to the right: x 202 to 271, y 0 to
        // 102. The foot is thinner than the stem (half width 51, not 64),
        // so its line stops half the foot's own stroke short of its tip,
        // at about (220, 51), whatever the trim (nothing at the foot is a
        // spur the trim takes). It used to stop up the stem at y 110, as
        // no point of the foot is 64 from its edge.
        let face = semibold();
        let line = |trim| lines_of(centre_line(&face, gid(&face, 'l'), trim, cap_units(&face)));
        let auto = line(Trim::Auto);
        // The same line by hand, but that only Auto puts the top exactly
        // under the flat end of the stem.
        let by_hand = line(Trim::Percent(1.0));
        assert_eq!(by_hand.len(), auto.len(), "{by_hand:?}");
        let counts = |l: &[Vec<[f64; 2]>]| l.iter().map(Vec::len).collect::<Vec<_>>();
        assert_eq!(counts(&by_hand), counts(&auto), "{by_hand:?} {auto:?}");
        for (p, q) in by_hand.iter().flatten().zip(auto.iter().flatten()) {
            assert!((p[0] - q[0]).hypot(p[1] - q[1]) < 0.5, "{p:?} {q:?}");
        }
        assert_eq!(auto.len(), 1, "{auto:?}");
        let b = ink(&face, 'l');
        let l = &auto[0];
        let lo = l.iter().map(|p| p[1]).fold(f64::MAX, f64::min);
        let hi = l.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
        // Within a sixth of the stem (the pen end's step and tolerance).
        let tol = 128.0 / 6.0;
        assert!((lo - 51.0).abs() < tol, "{lo} {auto:?}");
        assert!((hi - (b.y1 - 64.0)).abs() < tol, "{hi} {auto:?}");
        let foot = if l[0][1] < l[l.len() - 1][1] {
            l[0]
        } else {
            l[l.len() - 1]
        };
        assert!(
            (foot[0] - 220.0).abs() < tol && (foot[1] - 51.0).abs() < tol,
            "{foot:?} {auto:?}"
        );
    }

    #[test]
    fn a_bold_i_is_one_straight_stem_with_auto() {
        // Plex SemiBold's "I" has slab serifs. The pixel chain of one of
        // them runs off into its outer corner, which makes it longer than
        // the trim, though it reaches no farther past the stem than the
        // others: all four go, and the line is the stem alone.
        let face = semibold();
        let lines = lines_of(centre_line(
            &face,
            gid(&face, 'I'),
            Trim::Auto,
            cap_units(&face),
        ));
        assert_eq!(lines.len(), 1, "{lines:?}");
        let xs = crossings(&face, 'I', 349.0);
        assert_eq!(xs.len(), 2, "{xs:?}");
        let (mid, stem) = ((xs[0] + xs[1]) / 2.0, xs[1] - xs[0]);
        for p in &lines[0] {
            assert!((p[0] - mid).abs() < stem / 12.0, "{p:?} {mid}");
        }
    }

    #[test]
    fn a_bold_t_and_f_keep_their_crossbars_with_auto() {
        // The bars of Plex SemiBold's "t" and "f" stand out less than the
        // trim past the stem on the left. They cross the stem straight
        // through: a stroke, which reaches left past the stem's middle.
        let face = semibold();
        for c in ['t', 'f'] {
            let lines = lines_of(centre_line(
                &face,
                gid(&face, c),
                Trim::Auto,
                cap_units(&face),
            ));
            let xs = crossings(&face, c, 100.0);
            assert_eq!(xs.len(), 2, "{c} {xs:?}");
            let left = lines
                .iter()
                .flatten()
                .map(|p| p[0])
                .fold(f64::INFINITY, f64::min);
            assert!(
                left < xs[0],
                "{c}: leftmost {left}, stem from {} {lines:?}",
                xs[0]
            );
        }
    }

    #[test]
    fn a_bold_4_keeps_its_bar_past_the_stem() {
        // Plex SemiBold's "4": the bar runs on past the stem to the right,
        // where it meets the stem's foot and the closed counter in one
        // junction. The short arm and the foot are strokes, not spurs: the
        // line reaches right of the stem.
        let face = semibold();
        let lines = lines_of(centre_line(
            &face,
            gid(&face, '4'),
            Trim::Auto,
            cap_units(&face),
        ));
        let xs = crossings(&face, '4', 100.0);
        assert_eq!(xs.len(), 2, "{xs:?}");
        let right = lines
            .iter()
            .flatten()
            .map(|p| p[0])
            .fold(f64::NEG_INFINITY, f64::max);
        assert!(
            right > xs[1],
            "rightmost {right}, stem to {} {lines:?}",
            xs[1]
        );
    }

    #[test]
    fn hebrew_bars_and_feet_are_strokes_not_serifs() {
        // Plex Hebrew's "dalet" and "zayin": the top bar runs on past the
        // leg it rests on. Its "tav": the left leg ends in a short foot to
        // the left. All are strokes the pen draws.
        let face = fixture("IBMPlexSansHebrew-Regular.ttf");
        for c in ['ד', 'ז'] {
            let xs = crossings(&face, c, 200.0);
            let (_, hi, lines) = reach_of(&face, c);
            assert!(hi > xs[xs.len() - 1], "{c}: {hi} {xs:?} {lines:?}");
        }
        let xs = crossings(&face, 'ת', 200.0);
        let (lo, _, lines) = reach_of(&face, 'ת');
        assert!(lo < xs[0], "{lo} {xs:?} {lines:?}");
    }

    #[test]
    fn arabic_tah_keeps_the_left_end_of_its_base() {
        // Plex Arabic's "tah": its base runs on left, well past the stem.
        let face = fixture("IBMPlexSansArabic-Regular.ttf");
        let xs = crossings(&face, 'ط', 600.0);
        let (lo, _, lines) = reach_of(&face, 'ط');
        assert!(lo < xs[0] - 50.0, "{lo} {xs:?} {lines:?}");
    }

    #[test]
    fn a_bold_e_turns_from_its_bar_into_its_bowl_without_a_step() {
        // Plex SemiBold's "e": the bar (its middle at y 269) runs right
        // into the bowl and turns up it. Near the turn, cuts at right
        // angles to the line run out of the bar into the aperture below
        // it, and their middles step down and back. The line must turn
        // in one sweep: right and up together, never back.
        let face = semibold();
        let lines = lines_of(centre_line(
            &face,
            gid(&face, 'e'),
            Trim::Auto,
            cap_units(&face),
        ));
        for line in &lines {
            let turn: Vec<_> = line
                .iter()
                .filter(|p| p[0] > 300.0 && p[1] > 250.0 && p[1] < 320.0)
                .collect();
            for w in turn.windows(2) {
                let (dx, dy) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
                assert!(
                    dx * dy >= -0.5,
                    "a step at {:?} {:?} in {turn:?}",
                    w[0],
                    w[1]
                );
            }
        }
    }

    #[test]
    fn a_bold_i_stops_half_a_stroke_short_of_its_ends() {
        let face = semibold();
        // Plex's "I" has serifs, whose arms (about 150 to 185 units) Auto
        // only just prunes (164): 40 % of the cap height (279) takes them
        // for sure, so this test is about the pen ends alone.
        let lines = lines_of(centre_line(
            &face,
            gid(&face, 'I'),
            Trim::Percent(40.0),
            cap_units(&face),
        ));
        assert_eq!(lines.len(), 1, "{lines:?}");
        let b = ink(&face, 'I');
        // The stem's width half way up (Plex's "I" has serifs).
        let outline = glyph_outline(&face, gid(&face, 'I')).unwrap();
        let across = kurbo::Line::new((-1000.0, b.center().y), (2000.0, b.center().y));
        let mut xs: Vec<f64> = outline
            .segments()
            .flat_map(|s| {
                s.intersect_line(across)
                    .into_iter()
                    .map(move |h| s.eval(h.segment_t).x)
            })
            .collect();
        xs.sort_by(f64::total_cmp);
        assert_eq!(xs.len(), 2, "{xs:?}");
        let stem = xs[1] - xs[0];
        let half = stem / 2.0;
        let line = &lines[0];
        let (lo, hi) = line.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| {
            (lo.min(p[1]), hi.max(p[1]))
        });
        // Within a pixel (a sixth of the stroke) of half a stroke short.
        let tol = stem / 6.0;
        assert!((lo - (b.y0 + half)).abs() < tol, "{lo} {b:?}");
        assert!((hi - (b.y1 - half)).abs() < tol, "{hi} {b:?}");
        let mid = (xs[0] + xs[1]) / 2.0;
        for p in line {
            assert!((p[0] - mid).abs() < stem / 12.0, "{p:?} {mid}");
        }
    }

    #[test]
    fn plex_o_gives_one_closed_loop() {
        let face = semibold();
        let cap = cap_units(&face);
        let outline = glyph_outline(&face, gid(&face, 'O')).unwrap();
        let lines = lines_of(centre_line(&face, gid(&face, 'O'), Trim::Auto, cap));
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        assert_eq!(line.first(), line.last());
        // The O's two edges, outer (larger box) first.
        let mut edges: Vec<BezPath> = Vec::new();
        for el in outline.elements() {
            if let PathEl::MoveTo(_) = el {
                edges.push(BezPath::new());
            }
            edges.last_mut().unwrap().push(*el);
        }
        assert_eq!(edges.len(), 2);
        let off = |edge: &BezPath, p: Point| {
            edge.segments()
                .map(|s| s.nearest(p, 1e-9).distance_sq.sqrt())
                .fold(f64::INFINITY, f64::min)
        };
        let mut worst: f64 = 0.0;
        for w in line.windows(2) {
            let (a, b) = (Point::new(w[0][0], w[0][1]), Point::new(w[1][0], w[1][1]));
            for p in [a, a.midpoint(b)] {
                let d = (off(&edges[0], p) - off(&edges[1], p)).abs() / 2.0;
                worst = worst.max(d);
            }
        }
        eprintln!(
            "O: worst {worst} units off the mid-line, {} points",
            line.len()
        );
        // Smoothing the curve costs a little over the skeleton's own line
        // (2.8 units here, 1.9 before): 0.04 mm at a cap height of 10 mm.
        assert!(worst < 0.005 * cap, "{worst} units off the mid-line");
    }

    #[test]
    fn a_heavy_h_keeps_both_stems() {
        // An "H" as heavy as Arial Black's: stems 220 wide, a bar 200
        // thick, 700 tall. The halves of each stem beside the bar are
        // short for their width, yet they are strokes: both stems run
        // from near the foot to near the top.
        let h = ring(&[
            [0.0, 0.0],
            [220.0, 0.0],
            [220.0, 250.0],
            [430.0, 250.0],
            [430.0, 0.0],
            [650.0, 0.0],
            [650.0, 700.0],
            [430.0, 700.0],
            [430.0, 450.0],
            [220.0, 450.0],
            [220.0, 700.0],
            [0.0, 700.0],
        ]);
        let lines = lines_of(centre_of(&h, Trim::Auto, 700.0));
        for x in [110.0, 540.0] {
            let ys: Vec<f64> = lines
                .iter()
                .flatten()
                .filter(|p| (p[0] - x).abs() < 40.0)
                .map(|p| p[1])
                .collect();
            let lo = ys.iter().copied().fold(f64::INFINITY, f64::min);
            let hi = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            assert!(lo < 200.0 && hi > 500.0, "{x}: {lo} {hi} {lines:?}");
        }
    }

    #[test]
    fn overlapping_contours_are_united_first() {
        // Two bars drawn the same way round, crossing: read even-odd, the
        // crossing would be a hole.
        let mut plus = ring(&[[0.0, 270.0], [600.0, 270.0], [600.0, 330.0], [0.0, 330.0]]);
        plus.extend(ring(&[
            [270.0, 0.0],
            [330.0, 0.0],
            [330.0, 600.0],
            [270.0, 600.0],
        ]));
        let lines = lines_of(centre_of(&plus, Trim::Auto, 600.0));
        assert!((1..=2).contains(&lines.len()), "{lines:?}");
        for l in &lines {
            assert_ne!(l.first(), l.last(), "a loop round a hole: {l:?}");
            // Each line runs through the crossing.
            assert!(
                l.iter().any(|p| (p[0] - 300.0).hypot(p[1] - 300.0) < 10.0)
                    || l.windows(2).any(|w| {
                        kurbo::Line::new((w[0][0], w[0][1]), (w[1][0], w[1][1]))
                            .nearest(Point::new(300.0, 300.0), 1e-9)
                            .distance_sq
                            .sqrt()
                            < 10.0
                    }),
                "{l:?}"
            );
        }
        let total: f64 = lines.iter().map(|l| length(l)).sum();
        assert!((900.0..=1200.0).contains(&total), "{total}");
    }

    #[test]
    fn a_dot_becomes_a_short_line() {
        let face = semibold();
        let b = ink(&face, '.');
        let lines = lines_of(centre_line(
            &face,
            gid(&face, '.'),
            Trim::Auto,
            cap_units(&face),
        ));
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        assert!(
            l.windows(2).all(|w| (w[1][1] - w[0][1]).abs() < 1.0),
            "{l:?}"
        );
        let len = length(l);
        assert!(
            (0.1 * b.width()..=b.width()).contains(&len),
            "{len} of {}",
            b.width()
        );
        let mid = [(l[0][0] + l[l.len() - 1][0]) / 2.0, l[0][1]];
        assert!(
            (mid[0] - b.center().x).abs() < 2.0 && (mid[1] - b.center().y).abs() < 2.0,
            "{mid:?} {b:?}"
        );
        // A comma is narrow and small too, but its line is long: it stays a
        // slanted stroke.
        let lines = lines_of(centre_line(
            &face,
            gid(&face, ','),
            Trim::Auto,
            cap_units(&face),
        ));
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        let (first, last) = (l[0], l[l.len() - 1]);
        assert!(
            (last[1] - first[1]).abs() > length(l) / 2.0,
            "a comma drawn as a dash: {l:?}"
        );
        // A colon is two dots.
        let lines = lines_of(centre_line(
            &face,
            gid(&face, ':'),
            Trim::Auto,
            cap_units(&face),
        ));
        assert_eq!(lines.len(), 2, "{lines:?}");
        for l in &lines {
            assert!(
                l.windows(2).all(|w| (w[1][1] - w[0][1]).abs() < 1.0),
                "{l:?}"
            );
        }
    }

    #[test]
    fn a_line_shrunk_to_a_point_is_dropped() {
        let lines = drawable(
            vec![vec![[1.0, 2.0]], vec![[1.0, 2.0], [3.0, 2.0]], Vec::new()],
            10.0,
        );
        assert_eq!(lines, vec![vec![[10.0, 20.0], [30.0, 20.0]]]);
    }

    #[test]
    fn the_same_glyph_is_built_once() {
        let face = semibold();
        let before = RUNS.with(std::cell::Cell::get);
        // A trim no other test uses, so the cache starts cold here.
        let trim = Trim::Percent(37.5);
        let a = centre_line(&face, gid(&face, 'H'), trim, cap_units(&face));
        let b = centre_line(&face, gid(&face, 'H'), trim, cap_units(&face));
        assert_eq!(a, b);
        assert_eq!(RUNS.with(std::cell::Cell::get) - before, 1);
    }

    #[test]
    fn a_fat_blob_with_a_hairline_is_wide() {
        // A 600 square with a 3000 x 10 hairline: mean width 2 x 390000 /
        // 8400 = 93, so the widest half width allowed is 139, and the
        // square's middle is 300 from its edge.
        let blob = ring(&[
            [0.0, 0.0],
            [600.0, 0.0],
            [600.0, 295.0],
            [3600.0, 295.0],
            [3600.0, 305.0],
            [600.0, 305.0],
            [600.0, 600.0],
            [0.0, 600.0],
        ]);
        assert_eq!(centre_of(&blob, Trim::Auto, 698.0), GlyphLine::Wide);
    }

    #[test]
    fn the_wide_note_counts() {
        assert_eq!(
            wide_note(1),
            "1 letter is too bold for a centre line and is drawn around its edge. A thinner style works better."
        );
        assert_eq!(
            wide_note(3),
            "3 letters are too bold for a centre line and are drawn around their edge. A thinner style works better."
        );
    }

    #[test]
    fn trimming_more_removes_serif_spurs() {
        // An "I" with slab serifs: a stem 80 wide, serifs 30 thick from 20
        // to 580. Area 51200 + 33600 = 84800, edge 3480, so the mean width
        // is 48.7 and Auto prunes spurs up to three half widths, 73. Each
        // serif arm runs about 265 from the stem's middle: Auto keeps it,
        // 40 % of a cap height of 800 (320) takes it.
        let serif_i = ring(&[
            [20.0, 0.0],
            [580.0, 0.0],
            [580.0, 30.0],
            [340.0, 30.0],
            [340.0, 670.0],
            [580.0, 670.0],
            [580.0, 700.0],
            [20.0, 700.0],
            [20.0, 670.0],
            [260.0, 670.0],
            [260.0, 30.0],
            [20.0, 30.0],
        ]);
        let auto = lines_of(centre_of(&serif_i, Trim::Auto, 800.0));
        assert!(auto.len() >= 3, "{auto:?}");
        let total: f64 = auto.iter().map(|l| length(l)).sum();
        assert!(total > 1500.0, "{total} {auto:?}");
        let trimmed = lines_of(centre_of(&serif_i, Trim::Percent(40.0), 800.0));
        assert_eq!(trimmed.len(), 1, "{trimmed:?}");
        for p in &trimmed[0] {
            assert!((p[0] - 300.0).abs() < 5.0, "{p:?}");
        }
    }

    /// The lines of the letter `c` of `face` with Auto.
    fn auto(face: &Face, c: char) -> Vec<Vec<[f64; 2]>> {
        lines_of(centre_line(face, gid(face, c), Trim::Auto, cap_units(face)))
    }

    /// The same in the default font.
    fn plex(c: char) -> Vec<Vec<[f64; 2]>> {
        auto(&semibold(), c)
    }

    /// The lines of every piece as the skeleton draws them.
    fn today(outline: &BezPath, trim: Trim, cap: f64) -> Vec<Vec<[f64; 2]>> {
        let pieces = pieces_of(outline, trim, cap).expect("not too bold");
        let old = pieces.into_iter().flat_map(|p| p.old).collect();
        drawable(old, units_per_nominal(cap))
    }

    /// How far `p` lies from the nearest place of `lines`.
    fn off(p: [f64; 2], lines: &[Vec<[f64; 2]>]) -> f64 {
        let p = Point::new(p[0], p[1]);
        lines
            .iter()
            .flat_map(|l| l.windows(2))
            .map(|w| {
                let seg = kurbo::Line::new((w[0][0], w[0][1]), (w[1][0], w[1][1]));
                seg.nearest(p, 1e-9).distance_sq.sqrt()
            })
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn plex_a_has_a_point() {
        // Today the top of the "A" is a blunt cap of many short steps.
        let lines = plex('A');
        let top = lines
            .iter()
            .flatten()
            .map(|p| p[1])
            .fold(f64::MIN, f64::max);
        let cap = cap_units(&semibold());
        let near_top: Vec<_> = lines
            .iter()
            .flatten()
            .filter(|p| p[1] > top - 0.1 * cap)
            .collect();
        assert_eq!(near_top.len(), 1, "one point at the top: {lines:?}");
    }

    #[test]
    fn plex_n_has_upright_stems() {
        // Two stems and the diagonal in one line. Today the stems bend into
        // it well below their ends.
        let lines = plex('N');
        assert_eq!(lines.len(), 1, "{lines:?}");
        let l = &lines[0];
        let n = l.len();
        for (a, b) in [(l[0], l[1]), (l[n - 2], l[n - 1])] {
            assert!((a[0] - b[0]).abs() < 1e-6, "a stem that leans: {l:?}");
            assert!((a[1] - b[1]).abs() > 0.8 * cap_units(&semibold()), "{l:?}");
        }
    }

    /// The weights of IBM Plex Sans that FlatCraft ships, by name.
    fn shipped() -> Vec<(String, Face)> {
        let lib = FontLibrary::shipped();
        let families = lib.families_now();
        let styles = families.iter().flat_map(|f| &f.styles);
        let faces: Vec<_> = styles
            .map(|s| match lib.try_find(&s.id) {
                Lookup::Found(face) => (s.id.style.to_string(), face),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(faces.len(), 3);
        faces
    }

    #[test]
    fn the_legs_of_plex_n_m_and_v_are_straight() {
        // Each edge of their legs turns by about 2 degrees half way.
        for (weight, face) in shipped() {
            // The diagonal of the "4" keeps its bend at the top: straight on
            // it would leave the letter beside the stem.
            for (c, points) in [('N', 4), ('M', 5), ('V', 3), ('v', 3), ('4', 7)] {
                let lines = auto(&face, c);
                assert_eq!(lines.len(), 1, "{weight} {c}: {lines:?}");
                assert_eq!(lines[0].len(), points, "{weight} {c}: {lines:?}");
            }
        }
    }

    #[test]
    fn the_arches_of_plex_leave_their_stems_in_a_curve() {
        for (weight, face) in shipped() {
            let stroke = crossings(&face, 'l', 400.0);
            let stroke = stroke[1] - stroke[0];
            for (letters, arches) in [("nuhrG", 1), ("bdpqm", 2)] {
                for c in letters.chars() {
                    let lines = auto(&face, c);
                    // The lines that end on another one, from there on.
                    let mut found = 0;
                    for (n, l) in lines.iter().enumerate() {
                        let mut others = lines.clone();
                        others.remove(n);
                        for back in [false, true] {
                            let mut l = l.clone();
                            if back {
                                l.reverse();
                            }
                            if off(l[0], &others) > 1e-6 {
                                continue;
                            }
                            found += 1;
                            // It bends evenly, over a stroke and a half.
                            let way = |k: usize| {
                                Point::from((l[k][0], l[k][1]))
                                    - Point::from((l[k - 1][0], l[k - 1][1]))
                            };
                            let (mut k, mut long, mut sum) = (2, way(1).hypot(), 0.0);
                            while k < l.len() && long < 1.5 * stroke {
                                let turn = way(k - 1).cross(way(k)).atan2(way(k - 1).dot(way(k)));
                                assert!(turn.abs().to_degrees() < 10.0, "{weight} {c}: {l:?}");
                                sum += turn.to_degrees();
                                long += way(k).hypot();
                                k += 1;
                            }
                            assert!(sum.abs() > 10.0, "{weight} {c}: {sum}: {l:?}");
                        }
                    }
                    assert_eq!(found, arches, "{weight} {c}: {lines:?}");
                }
            }
        }
    }

    #[test]
    fn plex_k_has_straight_arms() {
        // Today the stem is dented where the arm and the leg join it.
        let lines = plex('K');
        for l in &lines {
            let chord = [vec![l[0], l[l.len() - 1]]];
            for &p in l {
                assert!(off(p, &chord) < 3.0, "{p:?} off a straight line: {lines:?}");
            }
        }
        let stem = crossings(&semibold(), 'K', 100.0);
        let middle = (stem[0] + stem[1]) / 2.0;
        let on_stem = lines
            .iter()
            .filter(|l| l.iter().all(|p| (p[0] - middle).abs() < 0.5));
        assert_eq!(
            on_stem.count(),
            1,
            "one straight stem at {middle}: {lines:?}"
        );
    }

    #[test]
    fn plex_e_acute_keeps_its_slant() {
        let face = semibold();
        // The accent is the piece above the "e". It has no side branch, so
        // a trim by hand leaves it as it is.
        let e_top = ink(&face, 'e').y1;
        for trim in [Trim::Auto, Trim::Percent(25.0)] {
            let lines = lines_of(centre_line(&face, gid(&face, 'é'), trim, cap_units(&face)));
            let accent: Vec<_> = lines
                .iter()
                .filter(|l| l.iter().all(|p| p[1] > e_top))
                .collect();
            assert_eq!(accent.len(), 1, "{trim:?}: {lines:?}");
            let (a, z) = (accent[0][0], accent[0][accent[0].len() - 1]);
            let slant = ((z[1] - a[1]) / (z[0] - a[0])).atan().to_degrees();
            assert!(
                (25.0..65.0).contains(&slant),
                "{trim:?} {slant}: {accent:?}"
            );
        }
    }

    /// An "N" 10 tall with stems 1 wide, so narrow (about 14 degrees) that
    /// one of its two corners is not found and the line would get a hook:
    /// its old line stays.
    fn narrow_n(at: f64) -> BezPath {
        let p = |x: f64, y: f64| [x + at, y];
        ring(&[
            p(0.0, 0.0),
            p(1.0, 0.0),
            p(1.0, 6.5),
            p(2.2, 0.0),
            p(3.3, 0.0),
            p(3.3, 10.0),
            p(2.3, 10.0),
            p(2.3, 3.5),
            p(1.1, 10.0),
            p(0.0, 10.0),
        ])
    }

    /// An "L" 1 wide, whose corner is round today and square drawn again.
    fn an_l() -> BezPath {
        ring(&[
            [0.0, 0.0],
            [6.0, 0.0],
            [6.0, 1.0],
            [1.0, 1.0],
            [1.0, 10.0],
            [0.0, 10.0],
        ])
    }

    #[test]
    fn a_letter_never_mixes_old_and_new() {
        let lines = |o: &BezPath| lines_of(centre_of(o, Trim::Auto, 10.0));
        // Alone the "L" is drawn again and the narrow "N" keeps its line.
        assert_ne!(lines(&an_l()), today(&an_l(), Trim::Auto, 10.0));
        let n = narrow_n(0.0);
        assert_eq!(lines(&n), today(&n, Trim::Auto, 10.0));
        // As two pieces of one letter both keep their old lines.
        let mut both = an_l();
        both.extend(narrow_n(9.0));
        assert_eq!(lines(&both), today(&both, Trim::Auto, 10.0));
    }

    #[test]
    fn a_trim_by_hand_is_respected() {
        let face = semibold();
        let cap = cap_units(&face);
        for trim in [1.0, 10.0, 25.0, 40.0] {
            let trim = Trim::Percent(trim);
            for c in "AEFHIKMNTYabdfhklmnpqrtuy14".chars() {
                let outline = glyph_outline(&face, gid(&face, c)).unwrap();
                let old = today(&outline, trim, cap);
                let half = {
                    // Half a stroke of the letter: of its "I" stem.
                    let xs = crossings(&face, 'l', 400.0);
                    (xs[1] - xs[0]) / 2.0
                };
                for l in lines_of(centre_of(&outline, trim, cap)) {
                    if l.first() == l.last() {
                        continue;
                    }
                    for end in [l[0], l[l.len() - 1]] {
                        let far = off(end, &old);
                        assert!(far <= half, "{c} {trim:?}: {end:?} is {far} away");
                    }
                }
            }
        }
    }

    /// An "n" 8 tall with strokes 1 wide, whose arch leaves the stem a
    /// stroke below its flat top: the skeleton has lost that top.
    fn low_n() -> BezPath {
        BezPath::from_svg(
            "M0,0 L1,0 L1,5 C1,6.6 1.4,7 3,7 C4.1,7 5,6.1 5,5 L5,0 L6,0 L6,5 \
             C6,6.7 4.7,8 3,8 C1.8,8 1.3,7.5 1,7 L1,8 L0,8 Z",
        )
        .expect("a path")
    }

    #[test]
    fn lost_ends_are_only_looked_for_with_auto() {
        let top = |trim| {
            let lines = lines_of(centre_of(&low_n(), trim, 8.0));
            let ys = lines.iter().flatten().filter(|p| p[0] < 1.0).map(|p| p[1]);
            ys.fold(f64::MIN, f64::max)
        };
        assert!((top(Trim::Auto) - 7.5).abs() < 0.01, "{}", top(Trim::Auto));
        // A small trim keeps the spur up into the top, so the skeleton
        // still has it. A larger one takes it, and it stays away.
        assert!(
            top(Trim::Percent(20.0)) < 7.3,
            "{}",
            top(Trim::Percent(20.0))
        );
    }

    #[test]
    fn an_end_far_from_the_old_line_does_not_count_as_trimmed() {
        // The old line from 0 to 4 and half a stroke of 1.
        let old = vec![vec![[0.0, 0.0], [4.0, 0.0]]];
        assert!(ends_stay(&[vec![[0.0, 0.0], [5.0, 0.0]]], &old, 1.0));
        assert!(!ends_stay(&[vec![[0.0, 0.0], [5.1, 0.0]]], &old, 1.0));
        assert!(!ends_stay(&[vec![[2.0, 1.1], [4.0, 0.0]]], &old, 1.0));
        // A loop has no free end.
        let ring = vec![[9.0, 9.0], [10.0, 9.0], [10.0, 10.0], [9.0, 9.0]];
        assert!(ends_stay(&[ring], &old, 1.0));
    }

    #[test]
    fn kept_old_says_which_letters_kept_their_line() {
        let face = semibold();
        let cap = cap_units(&face);
        assert!(!kept_old(&face, gid(&face, 'H'), Trim::Auto, cap));
        assert!(!kept_old(&face, gid(&face, ' '), Trim::Auto, cap));
        assert!(kept(&narrow_n(0.0), Trim::Auto, 10.0));
        assert!(!kept(&an_l(), Trim::Auto, 10.0));
    }
}
