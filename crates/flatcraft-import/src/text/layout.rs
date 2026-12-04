//! Shaping and the caret maths. A string is split into lines at `\n`. Each
//! line goes through the bidi algorithm, each of its runs is split again by
//! script, and each piece is shaped by harfrust. Outlines come from skrifa.
//!
//! Units: a [`Layout`] is in mm with y down, the first baseline at y = 0.
//! [`glyph_outline`] is in font units with y up; [`placed_outline`] flips it
//! once, into the layout's mm.

use std::ops::Range;

use flatcraft_core::text::Align;
pub use harfrust::Script;
use harfrust::{Buffer, Direction, ShapeOptions, ShaperFont};
use kurbo::{Affine, BezPath, Rect, Shape as _};
use skrifa::font::glyph::outline::{DrawOptions, PathSink};
use skrifa::{DrawMemory, GlyphId};
use unicode_bidi::ParagraphBidiInfo;

use super::library::Face;

/// What to lay out, and how.
#[derive(Debug, Clone, Copy)]
pub struct Settings<'a> {
    pub string: &'a str,
    /// The height of a capital letter, mm.
    pub size_mm: f64,
    /// Extra space after each letter, mm.
    pub letter_spacing_mm: f64,
    /// A factor on the font's own line height.
    pub line_spacing: f64,
    pub align: Align,
}

/// Laid-out text, in mm, y down. The first baseline is at y = 0, and the
/// lines are placed around x = 0 by their alignment.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub lines: Vec<Line>,
    /// mm per font unit.
    pub scale: f64,
    /// The characters the font has no letter for, each once, in order of
    /// first use. Never whitespace or control characters.
    pub missing: Vec<char>,
}

/// One line of a [`Layout`].
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// The line's own direction, from its first strong character.
    pub rtl: bool,
    /// The baseline.
    pub y: f64,
    /// The top and bottom of the line box: the font's ascender and
    /// descender around the baseline.
    pub top: f64,
    pub bottom: f64,
    /// The left and right ends of the letters, letter spacing included.
    pub x0: f64,
    pub x1: f64,
    /// Visual order, left to right.
    pub glyphs: Vec<PlacedGlyph>,
    /// The line in the whole string, without its `\n`.
    pub bytes: Range<usize>,
    /// The clusters, left to right: what the caret maths works on.
    cells: Vec<Cell>,
}

/// A glyph at its place, in mm.
#[derive(Debug, Clone, PartialEq)]
pub struct PlacedGlyph {
    pub gid: u32,
    /// The glyph's origin on the baseline.
    pub x: f64,
    pub y: f64,
    /// The advance shaping gave it, without letter spacing.
    pub advance: f64,
    /// The bytes of its cluster in the whole string.
    pub cluster: Range<usize>,
    pub rtl: bool,
    /// The font has no letter for this cluster (glyph 0, or a colour glyph
    /// with no outline). It keeps its advance but is never drawn.
    pub missing: bool,
}

/// One cluster of a line: its advance on the line, and the letter spacing
/// after it, so the cells of a line touch.
#[derive(Debug, Clone, PartialEq)]
struct Cell {
    left: f64,
    right: f64,
    /// The letter spacing after the cluster, on its right.
    gap: f64,
    bytes: Range<usize>,
    rtl: bool,
    /// Where each character of the cluster starts, in the whole string.
    chars: Vec<usize>,
}

/// One character's share of a cluster: a cluster of n characters is split
/// into n equal parts, in its direction.
struct Part {
    left: f64,
    right: f64,
    /// The character's bytes in the whole string.
    bytes: Range<usize>,
    rtl: bool,
}

impl Cell {
    fn parts(&self) -> impl Iterator<Item = Part> + '_ {
        let n = self.chars.len().max(1) as f64;
        let w = (self.right - self.left) / n;
        // The parts split the advance; the gap goes to the rightmost part.
        let rightmost = if self.rtl {
            0
        } else {
            self.chars.len().saturating_sub(1)
        };
        self.chars.iter().enumerate().map(move |(i, &start)| {
            let end = self.chars.get(i + 1).copied().unwrap_or(self.bytes.end);
            let k = i as f64;
            let (left, right) = if self.rtl {
                (self.right - (k + 1.0) * w, self.right - k * w)
            } else {
                (self.left + k * w, self.left + (k + 1.0) * w)
            };
            Part {
                left,
                right: if i == rightmost {
                    right + self.gap
                } else {
                    right
                },
                bytes: start..end,
                rtl: self.rtl,
            }
        })
    }
}

/// The height of a capital letter in font units: the font's cap height,
/// else the ink height of its "H", else 0.7 em. A text's size is this
/// height in mm.
pub fn cap_units(face: &Face) -> f64 {
    let font = &face.font;
    if let Some(cap) = font.metrics().cap_height.map(|c| c.to_f32() as f64)
        && cap > 0.0
    {
        return cap;
    }
    if let Some(gid) = font.charmap().map_unicode('H')
        && let Some(path) = glyph_outline(face, gid.to_u32())
    {
        let h = path.bounding_box().height();
        if h > 0.0 {
            return h;
        }
    }
    0.7 * f64::from(font.units_per_em())
}

/// The scripts that join their letters, where letter spacing would tear the
/// joins open.
const JOINING: [Script; 13] = [
    Script::ARABIC,
    Script::SYRIAC,
    Script::NKO,
    Script::MONGOLIAN,
    Script::MANDAIC,
    Script::ADLAM,
    Script::HANIFI_ROHINGYA,
    Script::MANICHAEAN,
    Script::PSALTER_PAHLAVI,
    Script::PHAGS_PA,
    Script::SOGDIAN,
    Script::CHORASMIAN,
    Script::OLD_UYGHUR,
];

/// Whether a cluster is in a joining script: the script of its first
/// character that is not Common or Inherited. Spaces, digits and
/// punctuation never join.
fn joins(cluster: &str) -> bool {
    cluster
        .chars()
        .map(|c| harfrust::unicode::script(c as u32))
        .find(|s| *s != Script::COMMON && *s != Script::INHERITED)
        .is_some_and(|s| JOINING.contains(&s))
}

/// A shaped cluster before letter spacing and alignment.
struct Pending {
    left: f64,
    right: f64,
    bytes: Range<usize>,
    rtl: bool,
    joining: bool,
    /// Its glyphs in the line's glyph list.
    glyphs: Range<usize>,
}

/// The font's ascender, descender and line gap in font units, with a
/// 1.2 em line when the font gives none.
fn line_metrics(face: &Face) -> (f64, f64, f64) {
    let em = f64::from(face.font.units_per_em());
    match face.font.metrics().h_line() {
        Some(l) => (
            l.ascender.to_f32() as f64,
            l.descender.to_f32() as f64,
            l.line_gap.to_f32() as f64,
        ),
        None => (0.96 * em, -0.24 * em, 0.0),
    }
}

/// The distance from one baseline to the next, mm, for a text of
/// `size_mm` with `line_spacing` in `face`. Line n of a [`Layout`] has its
/// baseline at n times this.
pub fn pitch(face: &Face, size_mm: f64, line_spacing: f64) -> f64 {
    let (ascender, descender, gap) = line_metrics(face);
    (ascender - descender + gap) * (size_mm / cap_units(face)) * line_spacing
}

/// Lays `s.string` out in `face`.
pub fn layout(face: &Face, s: &Settings) -> Layout {
    let scale = s.size_mm / cap_units(face);
    let (ascender, descender, _) = line_metrics(face);
    let pitch = pitch(face, s.size_mm, s.line_spacing);
    let shaper = ShaperFont::new(&face.font);
    let colour = face.font.color_glyphs();

    let mut lines = Vec::new();
    let mut missing_at: Vec<usize> = Vec::new();
    let mut start = 0;
    for (index, text) in s.string.split('\n').enumerate() {
        let bytes = start..start + text.len();
        start = bytes.end + 1;
        let y = index as f64 * pitch;
        let mut glyphs: Vec<PlacedGlyph> = Vec::new();
        let mut pending: Vec<Pending> = Vec::new();
        let mut rtl_line = false;
        let mut pen = 0.0;
        if !text.is_empty() {
            let bidi = ParagraphBidiInfo::new(text, None);
            rtl_line = bidi.paragraph_level.is_rtl();
            let (levels, runs) = bidi.visual_runs(0..text.len());
            for run in runs {
                let rtl = levels[run.start].is_rtl();
                let mut pieces = script_runs(&text[run.clone()]);
                if rtl {
                    pieces.reverse();
                }
                for (piece, script) in pieces {
                    let from = run.start + piece.start;
                    let sub = &text[from..run.start + piece.end];
                    let origin = bytes.start + from;
                    let mut buffer = Buffer::new();
                    buffer.push_str(sub);
                    buffer.set_direction(if rtl {
                        Direction::RightToLeft
                    } else {
                        Direction::LeftToRight
                    });
                    if script != Script::COMMON && script != Script::INHERITED {
                        buffer.set_script(Some(script));
                    }
                    buffer.guess_segment_properties();
                    if let Err(e) = harfrust::shape(&shaper, &mut buffer, ShapeOptions::new()) {
                        // A fresh buffer with a direction always shapes;
                        // tests catch a mistake, the app skips the piece.
                        debug_assert!(false, "shaping failed: {e:?}");
                        continue;
                    }
                    let infos = buffer.glyph_infos();
                    let positions = buffer.glyph_positions();
                    // A cluster ends where the next one starts, in logical
                    // order.
                    let mut starts: Vec<u32> = infos.iter().map(|i| i.cluster).collect();
                    starts.sort_unstable();
                    starts.dedup();
                    let end_of = |c: u32| {
                        let k = starts.partition_point(|&x| x <= c);
                        starts.get(k).map_or(sub.len(), |&e| e as usize)
                    };
                    let mut last: Option<u32> = None;
                    for (info, pos) in infos.iter().zip(positions) {
                        let cluster = origin + info.cluster as usize..origin + end_of(info.cluster);
                        if last != Some(info.cluster) {
                            pending.push(Pending {
                                left: pen,
                                right: pen,
                                bytes: cluster.clone(),
                                rtl,
                                joining: joins(&sub[info.cluster as usize..end_of(info.cluster)]),
                                glyphs: glyphs.len()..glyphs.len(),
                            });
                            last = Some(info.cluster);
                        }
                        let gid = info.glyph_id;
                        let advance = f64::from(pos.x_advance) * scale;
                        let missing = gid == 0
                            || (colour.get(GlyphId::new(gid)).is_some()
                                && glyph_outline(face, gid).is_none());
                        if missing {
                            missing_at.push(cluster.start);
                        }
                        glyphs.push(PlacedGlyph {
                            gid,
                            x: pen + f64::from(pos.x_offset) * scale,
                            y: y - f64::from(pos.y_offset) * scale,
                            advance,
                            cluster,
                            rtl,
                            missing,
                        });
                        pen += advance;
                        let p = pending.last_mut().expect("a cluster");
                        p.right = pen;
                        p.glyphs.end = glyphs.len();
                    }
                }
            }
        }

        // Letter spacing after each cluster, but not after the last one and
        // not between two clusters of a joining script.
        let mut shift = 0.0;
        let mut cells = Vec::with_capacity(pending.len());
        for (k, p) in pending.iter().enumerate() {
            for g in &mut glyphs[p.glyphs.clone()] {
                g.x += shift;
            }
            let gap = match pending.get(k + 1) {
                Some(next) if !(p.joining && next.joining) => s.letter_spacing_mm,
                _ => 0.0,
            };
            cells.push(Cell {
                left: p.left + shift,
                right: p.right + shift,
                gap,
                bytes: p.bytes.clone(),
                rtl: p.rtl,
                chars: s.string[p.bytes.clone()]
                    .char_indices()
                    .map(|(i, _)| p.bytes.start + i)
                    .collect(),
            });
            shift += gap;
        }
        let width = pen + shift;
        let x0 = match s.align {
            Align::Left => 0.0,
            Align::Centre => -width / 2.0,
            Align::Right => -width,
        };
        for g in &mut glyphs {
            g.x += x0;
        }
        for c in &mut cells {
            c.left += x0;
            c.right += x0;
        }
        lines.push(Line {
            rtl: rtl_line,
            y,
            top: y - ascender * scale,
            bottom: y - descender * scale,
            x0,
            x1: x0 + width,
            glyphs,
            bytes,
            cells,
        });
    }

    missing_at.sort_unstable();
    missing_at.dedup();
    let mut missing = Vec::new();
    for at in missing_at {
        let cluster = lines
            .iter()
            .flat_map(|l| &l.glyphs)
            .find(|g| g.cluster.start == at)
            .map(|g| g.cluster.clone())
            .unwrap_or(at..at);
        for c in s.string[cluster].chars() {
            if !c.is_whitespace() && !c.is_control() && !missing.contains(&c) {
                missing.push(c);
            }
        }
    }
    Layout {
        lines,
        scale,
        missing,
    }
}

/// Splits `s` where the script changes. Common and Inherited characters
/// (spaces, digits, punctuation, marks) join the run before them, or the run
/// after them at the start. A string of only those is one Common run.
pub fn script_runs(s: &str) -> Vec<(Range<usize>, Script)> {
    let mut runs: Vec<(Range<usize>, Script)> = Vec::new();
    for (i, c) in s.char_indices() {
        let end = i + c.len_utf8();
        let script = harfrust::unicode::script(c as u32);
        let neutral = script == Script::COMMON || script == Script::INHERITED;
        match runs.last_mut() {
            Some((range, current)) if neutral || *current == script => range.end = end,
            Some((_, current)) if *current == Script::COMMON => {
                // Only neutrals so far: they take this script.
                let (range, current) = runs.last_mut().expect("a run");
                range.end = end;
                *current = script;
            }
            Some(_) => runs.push((i..end, script)),
            None => runs.push((i..end, if neutral { Script::COMMON } else { script })),
        }
    }
    runs
}

/// Draws into a [`BezPath`].
struct Sink(BezPath);

impl PathSink for Sink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to((f64::from(x), f64::from(y)));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to((f64::from(x), f64::from(y)));
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0
            .quad_to((f64::from(cx), f64::from(cy)), (f64::from(x), f64::from(y)));
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.0.curve_to(
            (f64::from(cx0), f64::from(cy0)),
            (f64::from(cx1), f64::from(cy1)),
            (f64::from(x), f64::from(y)),
        );
    }
    fn close(&mut self) {
        self.0.close_path();
    }
}

/// The outline of glyph `gid` in font units, y up. `None` when it draws
/// nothing.
pub fn glyph_outline(face: &Face, gid: u32) -> Option<BezPath> {
    let glyph = face.font.outline_glyphs().get(GlyphId::new(gid))?;
    let mut sink = Sink(BezPath::new());
    glyph
        .draw(&DrawOptions::default(), DrawMemory::Scratch, &mut sink)
        .ok()?;
    (!sink.0.elements().is_empty()).then_some(sink.0)
}

/// The outline of `g` at its place in `l`, in mm, y down. `None` for a
/// missing glyph (its box is never cut) and for a glyph that draws nothing.
pub fn placed_outline(face: &Face, l: &Layout, g: &PlacedGlyph) -> Option<BezPath> {
    if g.missing {
        return None;
    }
    let mut path = glyph_outline(face, g.gid)?;
    path.apply_affine(Affine::new([l.scale, 0.0, 0.0, -l.scale, g.x, g.y]));
    Some(path)
}

/// Whether the first strong character of `string` is right-to-left. `None`
/// when it has no strong character.
pub fn first_strong_rtl(string: &str) -> Option<bool> {
    match unicode_bidi::get_base_direction_full(string) {
        unicode_bidi::Direction::Ltr => Some(false),
        unicode_bidi::Direction::Rtl => Some(true),
        unicode_bidi::Direction::Mixed => None,
    }
}

impl Layout {
    /// The line that holds `byte`. A byte at a line's end (its `\n`)
    /// belongs to that line; the byte after the `\n` to the next.
    pub fn line_of(&self, byte: usize) -> usize {
        self.lines
            .iter()
            .position(|l| byte <= l.bytes.end)
            .unwrap_or(self.lines.len().saturating_sub(1))
    }

    /// The caret before `byte`: its line and x. It sits on the trailing
    /// edge of the character before `byte`, by that character's direction
    /// (inside a cluster, on its part). At a line start it is the line's
    /// leading edge.
    pub fn caret(&self, byte: usize) -> (usize, f64) {
        let index = self.line_of(byte);
        let Some(line) = self.lines.get(index) else {
            return (0, 0.0);
        };
        let leading = if line.rtl { line.x1 } else { line.x0 };
        if byte <= line.bytes.start {
            return (index, leading);
        }
        let x = line
            .cells
            .iter()
            .flat_map(Cell::parts)
            .find(|p| p.bytes.start < byte && byte <= p.bytes.end)
            .map_or(leading, |p| if p.rtl { p.left } else { p.right });
        (index, x)
    }

    /// The byte index nearest to the point `x`, `y`: the line from `y`,
    /// then the character part under `x` and its nearer edge.
    pub fn hit(&self, x: f64, y: f64) -> usize {
        let Some(line) = self
            .lines
            .iter()
            .min_by(|a, b| distance(a, y).total_cmp(&distance(b, y)))
        else {
            return 0;
        };
        let parts: Vec<Part> = line.cells.iter().flat_map(Cell::parts).collect();
        let Some(part) = parts
            .iter()
            .find(|p| p.left <= x && x <= p.right)
            .or_else(|| parts.iter().min_by(|a, b| gap(a, x).total_cmp(&gap(b, x))))
        else {
            return line.bytes.start;
        };
        let left_edge = x - part.left < part.right - x;
        if left_edge != part.rtl {
            part.bytes.start
        } else {
            part.bytes.end
        }
    }

    /// One box per selected character part, from line top to line bottom.
    pub fn selection_boxes(&self, bytes: Range<usize>) -> Vec<Rect> {
        let mut boxes = Vec::new();
        for line in &self.lines {
            for p in line.cells.iter().flat_map(Cell::parts) {
                if bytes.start <= p.bytes.start && p.bytes.end <= bytes.end {
                    boxes.push(Rect::new(p.left, line.top, p.right, line.bottom));
                }
            }
        }
        boxes
    }
}

/// How far `y` is from the box of `line`; 0 inside it.
fn distance(line: &Line, y: f64) -> f64 {
    (line.top - y).max(y - line.bottom).max(0.0)
}

/// How far `x` is from `part`; 0 inside it.
fn gap(part: &Part, x: f64) -> f64 {
    (part.left - x).max(x - part.right).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::library::{FontLibrary, Lookup};
    use crate::text::testing::fixed_library;

    /// The style `style` of the family `family` in the test library.
    fn face(family: &str, style: &str) -> Face {
        let lib = fixed_library();
        let families = lib.families_now();
        let id = families
            .iter()
            .filter(|f| f.name == family)
            .flat_map(|f| f.styles.iter())
            .find(|s| s.id.style == style)
            .map(|s| s.id.clone())
            .unwrap_or_else(|| {
                let names: Vec<_> = families.iter().map(|f| &f.name).collect();
                panic!("no {family} {style} in {names:?}")
            });
        match lib.try_find(&id) {
            Lookup::Found(face) => face,
            other => panic!("not found: {other:?}"),
        }
    }

    fn semibold() -> Face {
        match fixed_library().try_find(&FontLibrary::default_font()) {
            Lookup::Found(face) => face,
            other => panic!("not found: {other:?}"),
        }
    }

    fn hebrew() -> Face {
        face("IBM Plex Sans Hebrew", "Regular")
    }

    fn arabic() -> Face {
        face("IBM Plex Sans Arabic", "Regular")
    }

    fn settings(string: &str, size_mm: f64) -> Settings<'_> {
        Settings {
            string,
            size_mm,
            letter_spacing_mm: 0.0,
            line_spacing: 1.0,
            align: Align::Left,
        }
    }

    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} is not {b} (within {tol})");
    }

    fn width(l: &Layout) -> f64 {
        l.lines[0].x1 - l.lines[0].x0
    }

    fn gids(l: &Layout) -> Vec<u32> {
        l.lines[0].glyphs.iter().map(|g| g.gid).collect()
    }

    /// The first character of each glyph's cluster, left to right.
    fn chars_left_to_right(s: &str, l: &Layout) -> Vec<char> {
        l.lines[0]
            .glyphs
            .iter()
            .map(|g| s[g.cluster.clone()].chars().next().unwrap())
            .collect()
    }

    #[test]
    fn size_is_the_cap_height() {
        let face = semibold();
        for size in [10.0, 1.0, 500.0] {
            let l = layout(&face, &settings("H", size));
            let g = &l.lines[0].glyphs[0];
            let bbox = placed_outline(&face, &l, g)
                .expect("an outline")
                .bounding_box();
            near(bbox.height(), size, 1e-4 * size.max(1.0));
            near(bbox.width(), size * 555.0 / 698.0, 1e-4 * size.max(1.0));
            // y grows down: the letter stands on the baseline at y = 0.
            near(bbox.y1, 0.0, 1e-4 * size.max(1.0));
        }
        let l = layout(&face, &settings("H", 10.0));
        let bbox = placed_outline(&face, &l, &l.lines[0].glyphs[0])
            .unwrap()
            .bounding_box();
        near(bbox.height(), 10.000, 1e-4);
        near(bbox.width(), 7.951, 1e-3);
        near(cap_units(&face), 698.0, 1e-9);
    }

    #[test]
    fn advances_and_spacing() {
        let face = semibold();
        let l = layout(&face, &settings("HI", 10.0));
        near(width(&l), 16.361, 0.001);
        near(l.lines[0].x0, 0.0, 1e-12);
        let spaced = layout(
            &face,
            &Settings {
                letter_spacing_mm: 1.0,
                ..settings("HI", 10.0)
            },
        );
        near(width(&spaced), 17.361, 0.001);
        let right = layout(
            &face,
            &Settings {
                align: Align::Right,
                ..settings("HI", 10.0)
            },
        );
        near(right.lines[0].x1, 0.0, 1e-9);
        near(width(&right), 16.361, 0.001);
        let centre = layout(
            &face,
            &Settings {
                align: Align::Centre,
                ..settings("HI", 10.0)
            },
        );
        near(centre.lines[0].x0, -centre.lines[0].x1, 1e-9);
        near(width(&centre), 16.361, 0.001);
    }

    #[test]
    fn lines_step_by_the_line_height() {
        let face = semibold();
        let l = layout(&face, &settings("H\nH", 10.0));
        assert_eq!(l.lines.len(), 2);
        near(l.lines[0].y, 0.0, 1e-12);
        near(l.lines[1].y, 18.625, 0.001);
        assert_eq!(l.lines[0].bytes, 0..1);
        assert_eq!(l.lines[1].bytes, 2..3);
        assert_eq!(l.lines[1].glyphs[0].cluster, 2..3);
        let double = layout(
            &face,
            &Settings {
                line_spacing: 2.0,
                ..settings("H\nH", 10.0)
            },
        );
        near(double.lines[1].y, 37.249, 0.001);
    }

    #[test]
    fn missing_characters_are_listed_once() {
        let face = semibold();
        let l = layout(&face, &settings("HשHש", 10.0));
        assert_eq!(l.missing, vec!['ש']);
        let missing: Vec<_> = l.lines[0].glyphs.iter().filter(|g| g.missing).collect();
        assert_eq!(missing.len(), 2);
        for g in missing {
            assert!(g.advance > 0.0);
            assert_eq!(&"HשHש"[g.cluster.clone()], "ש");
            assert!(placed_outline(&face, &l, g).is_none());
        }
        assert!(layout(&face, &settings("Hello", 10.0)).missing.is_empty());
        // Spaces are never listed.
        assert!(layout(&face, &settings("H H", 10.0)).missing.is_empty());
    }

    #[test]
    fn a_hebrew_word_runs_right_to_left() {
        let face = hebrew();
        let l = layout(&face, &settings("שלום", 10.0));
        assert!(l.lines[0].rtl);
        assert_eq!(gids(&l), vec![297, 289, 296, 309]);
        near(width(&l), 2133.0 * 10.0 / 698.0, 0.001);
        near(width(&l), 30.559, 0.001);
        assert!(l.lines[0].glyphs.iter().all(|g| g.rtl));
    }

    #[test]
    fn arabic_letters_join() {
        let face = arabic();
        assert_eq!(
            gids(&layout(&face, &settings("ببب", 10.0))),
            vec![544, 316, 389]
        );
        assert_eq!(gids(&layout(&face, &settings("ب", 10.0))), vec![512]);
    }

    #[test]
    fn spacing_never_opens_arabic_joins() {
        let face = arabic();
        let plain = layout(&face, &settings("ببب", 10.0));
        let spaced = layout(
            &face,
            &Settings {
                letter_spacing_mm: 1.0,
                ..settings("ببب", 10.0)
            },
        );
        near(width(&spaced), width(&plain), 1e-9);
    }

    #[test]
    fn spaces_in_arabic_still_take_letter_spacing() {
        // Clusters (visual): ب ب space ب ب. The joins stay closed; the
        // gaps on both sides of the space open: 2 x 1.0 mm.
        let face = arabic();
        let plain = layout(&face, &settings("بب بب", 10.0));
        let spaced = layout(
            &face,
            &Settings {
                letter_spacing_mm: 1.0,
                ..settings("بب بب", 10.0)
            },
        );
        near(width(&spaced) - width(&plain), 2.0, 1e-9);
    }

    #[test]
    fn brackets_mirror_in_a_right_to_left_line() {
        let face = hebrew();
        let s = "(שלום)";
        let l = layout(&face, &settings(s, 10.0));
        assert!(l.lines[0].rtl);
        let first = &l.lines[0].glyphs[0];
        let open = face.font.charmap().map_unicode('(').expect("a (");
        assert_eq!(first.gid, open.to_u32());
        // The leftmost glyph is the logical ")".
        assert_eq!(first.cluster, 9..10);
    }

    #[test]
    fn numbers_stay_left_to_right_in_a_right_to_left_line() {
        let face = hebrew();
        let s = "שלום 123";
        let l = layout(&face, &settings(s, 10.0));
        assert!(l.lines[0].rtl);
        assert_eq!(
            chars_left_to_right(s, &l),
            vec!['1', '2', '3', ' ', 'ם', 'ו', 'ל', 'ש']
        );
    }

    #[test]
    fn a_mixed_line_runs_ltr_rtl_ltr() {
        let face = hebrew();
        let s = "abc שלום def";
        let l = layout(&face, &settings(s, 10.0));
        assert!(!l.lines[0].rtl);
        assert_eq!(
            chars_left_to_right(s, &l),
            vec!['a', 'b', 'c', ' ', 'ם', 'ו', 'ל', 'ש', ' ', 'd', 'e', 'f']
        );
    }

    #[test]
    fn a_hebrew_line_with_latin_is_right_to_left() {
        let face = hebrew();
        let s = "שלום abc";
        let l = layout(&face, &settings(s, 10.0));
        assert!(l.lines[0].rtl);
        let chars = chars_left_to_right(s, &l);
        assert_eq!(chars.first(), Some(&'a'));
        assert_eq!(chars.last(), Some(&'ש'));
    }

    #[test]
    fn runs_split_by_script() {
        assert_eq!(
            script_runs("Hello Привет 1"),
            vec![(0..6, Script::LATIN), (6..20, Script::CYRILLIC)]
        );
        // Common characters at the start join the run after them.
        assert_eq!(script_runs("1 Hello"), vec![(0..7, Script::LATIN)]);
        assert_eq!(script_runs(""), vec![]);
    }

    #[test]
    fn the_caret_sits_on_the_trailing_edge() {
        let face = hebrew();
        let s = "abc שלום def";
        let l = layout(&face, &settings(s, 10.0));
        let left_of_hebrew = 1853.0 * 10.0 / 698.0;
        near(left_of_hebrew, 26.547, 0.001);
        near(l.caret(4).1, left_of_hebrew, 1e-9);
        near(l.caret(12).1, left_of_hebrew, 1e-9);
        let right_of_hebrew = left_of_hebrew + 2133.0 * 10.0 / 698.0;
        near(l.caret(6).1, right_of_hebrew - 752.0 * 10.0 / 698.0, 1e-9);
        assert_eq!(l.caret(0), (0, 0.0));

        let alone = layout(&face, &settings("שלום", 10.0));
        near(alone.caret(0).1, alone.lines[0].x1, 1e-12);
        near(alone.caret("שלום".len()).1, alone.lines[0].x0, 1e-12);

        // A later line starts at its own leading edge.
        let two = layout(&semibold(), &settings("H\nHI", 10.0));
        assert_eq!(two.caret(2), (1, 0.0));
        assert_eq!(two.line_of(1), 0);
        assert_eq!(two.line_of(2), 1);
    }

    #[test]
    fn the_caret_steps_through_a_ligature() {
        let face = semibold();
        let l = layout(&face, &settings("fi", 10.0));
        let glyphs = &l.lines[0].glyphs;
        assert_eq!(glyphs.len(), 1);
        let lig = face
            .font
            .glyph_by_name("uniFB01")
            .expect("uniFB01 in Plex Sans SemiBold");
        assert_eq!(glyphs[0].gid, lig.to_u32());
        let advance = 624.0 * 10.0 / 698.0;
        near(glyphs[0].advance, advance, 1e-9);
        assert_eq!(glyphs[0].cluster, 0..2);
        near(l.caret(1).1, advance / 2.0, 1e-9);
        near(l.caret(2).1, advance, 1e-9);
        assert_eq!(l.hit(advance * 0.45, 0.0), 1);
        assert_eq!(l.hit(advance * 0.55, 0.0), 1);
        assert_eq!(l.hit(advance * 0.1, 0.0), 0);
        assert_eq!(l.hit(advance * 0.9, 0.0), 2);
        // With letter spacing the parts still split the advance; the gap
        // stays after the cluster.
        let spaced = layout(
            &face,
            &Settings {
                letter_spacing_mm: 1.0,
                ..settings("fi!", 10.0)
            },
        );
        near(spaced.caret(1).1, advance / 2.0, 1e-9);
        near(spaced.caret(2).1, advance + 1.0, 1e-9);
        // One box per character of the ligature.
        let boxes = l.selection_boxes(0..1);
        assert_eq!(boxes.len(), 1);
        near(boxes[0].x0, 0.0, 1e-9);
        near(boxes[0].x1, advance / 2.0, 1e-9);
        assert_eq!(l.selection_boxes(0..2).len(), 2);
    }

    #[test]
    fn hit_and_caret_agree() {
        let cases = [
            (semibold(), "fi"),
            (hebrew(), "abc שלום def"),
            (hebrew(), "שלום abc"),
            (hebrew(), "שלום"),
            (semibold(), "first\nHI"),
        ];
        for (face, s) in &cases {
            for spacing in [0.0, 1.0] {
                let l = layout(
                    face,
                    &Settings {
                        letter_spacing_mm: spacing,
                        ..settings(s, 10.0)
                    },
                );
                for b in (0..=s.len()).filter(|&b| s.is_char_boundary(b)) {
                    let (li, x) = l.caret(b);
                    let line = &l.lines[li];
                    // Toward the character before b, or into the line at its start.
                    let toward_left = if b == line.bytes.start {
                        line.rtl
                    } else {
                        let g = line
                            .glyphs
                            .iter()
                            .find(|g| g.cluster.start < b && b <= g.cluster.end)
                            .expect("a glyph before the caret");
                        !g.rtl
                    };
                    let step = if toward_left { -0.001 } else { 0.001 };
                    assert_eq!(
                        l.hit(x + step, line.y),
                        b,
                        "{s:?} byte {b} spacing {spacing}"
                    );
                }
            }
        }
    }

    #[test]
    fn selection_boxes_cover_the_selected_characters() {
        let face = hebrew();
        let s = "abc שלום def";
        let l = layout(&face, &settings(s, 10.0));
        let line = &l.lines[0];
        // "c ש": c and the space on the left, ש at the right end of the block.
        let boxes = l.selection_boxes(2..6);
        assert_eq!(boxes.len(), 3);
        for b in &boxes {
            near(b.y0, line.top, 1e-12);
            near(b.y1, line.bottom, 1e-12);
        }
        assert!(line.top < 0.0 && line.bottom > 0.0);
        let unit = 10.0 / 698.0;
        let c_left = (534.0 + 580.0) * unit;
        let hebrew_left = 1853.0 * unit;
        let hebrew_right = hebrew_left + 2133.0 * unit;
        let mut xs: Vec<(f64, f64)> = boxes.iter().map(|b| (b.x0, b.x1)).collect();
        xs.sort_by(|a, b| a.0.total_cmp(&b.0));
        near(xs[0].0, c_left, 1e-9);
        near(xs[0].1, c_left + 503.0 * unit, 1e-9);
        near(xs[1].0, c_left + 503.0 * unit, 1e-9);
        near(xs[1].1, hebrew_left, 1e-9);
        near(xs[2].0, hebrew_right - 752.0 * unit, 1e-9);
        near(xs[2].1, hebrew_right, 1e-9);
        assert!(l.selection_boxes(3..3).is_empty());
    }

    #[test]
    fn the_first_strong_character_decides() {
        assert_eq!(first_strong_rtl("123 שלום"), Some(true));
        assert_eq!(first_strong_rtl("abc"), Some(false));
        assert_eq!(first_strong_rtl("123 ..."), None);
        assert_eq!(first_strong_rtl(""), None);
    }

    #[test]
    fn empty_lines_keep_their_place() {
        let face = semibold();
        let l = layout(&face, &settings("H\n\nH", 10.0));
        assert_eq!(l.lines.len(), 3);
        assert_eq!(l.lines[1].bytes, 2..2);
        assert!(l.lines[1].glyphs.is_empty());
        assert_eq!(l.caret(2), (1, 0.0));
        let y = l.lines[1].y;
        assert_eq!(l.hit(5.0, y), 2);
        let empty = layout(&face, &settings("", 10.0));
        assert_eq!(empty.lines.len(), 1);
        assert_eq!(empty.caret(0), (0, 0.0));
        assert_eq!(empty.hit(3.0, 0.0), 0);
    }
}
