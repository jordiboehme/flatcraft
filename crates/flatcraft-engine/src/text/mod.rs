//! Text objects: words set in a font become the cut geometry and a
//! paths-only `text.svg` source, placed so the alignment point of the first
//! baseline stays where it is on the mat. Single-line pen fonts are
//! found by the shape of their letters (see [`scan`] for all faces).

mod build;
pub mod centre;
pub mod scan;

use flatcraft_core::document::Object;
use flatcraft_core::text::{Align, Draw, FontId, SIZE_MM, Text, Trim};
use flatcraft_core::transform::Transform;
use flatcraft_import::text::library::{FontLibrary, Lookup};
use kurbo::{Affine, Point, Rect, Vec2};

pub use build::build;
pub(crate) use build::face_is_single_line;
#[cfg(feature = "build-counters")]
pub use build::{build_cache_misses, kept_placements, line_read_backs};
pub use centre::wide_note;

use crate::offset::num;

/// The name of a text's source.
pub const SOURCE_NAME: &str = "text.svg";

/// Refusals and notes about texts.
pub const EMPTY_WORDS: &str = "Type at least one character.";
pub const NO_GLYPHS: &str = "None of these characters is in {font}.";
pub const TOO_MANY_CHARS: &str = "A text holds at most 2000 characters.";
pub const NOT_A_TEXT: &str = "{id} is not a text";
/// Why Convert to paths refuses objects that are neither texts nor basic
/// shapes.
pub const NOT_A_TEXT_OR_SHAPE: &str = "{id} is not a text, handwriting or a shape";
pub const NO_SUCH_FONT: &str =
    "No installed font is called {name}. fonts.list names the fonts on this computer.";
pub const STILL_LOOKING: &str =
    "FlatCraft is still looking for the fonts on this computer. Try again in a moment.";
pub const TEXT_CUT_FIXED: &str = "Each path of a text is cut once, around the letters or along their centre lines, so its strokes and stroke threshold stay as they are. Its overcut_mm works, and its line mode too while it is drawn as an outline.";
pub const SINGLE_LINE_OUTLINE: &str = "This is a single-line font: its letters have no inside, so Outline cuts along the strokes. Pick a filled font to cut letters out.";
pub const FONT_MISSING: &str = "This text uses {font}, which is not installed on this computer. It still cuts, moves and resizes as it is. To change its words or other settings, install the font, or pick another font for it.";
pub const CENTRE_CUT_FIXED: &str = "Centre line text is cut along its lines. Switch the text to Outline to cut around the letters (a single-line font is cut along its strokes either way).";
/// Why the shape commands (Edit shapes) do not work on a text.
pub const TEXT_NO_SHAPES: &str =
    "Text is edited as words. Convert it to paths first, then edit its shapes.";
/// Why Reload, Relink and Trace again do not work on a text.
pub const TEXT_NO_FILE: &str = "Text has no file to reload.";
/// The `note` of Break apart when it broke a text.
pub const BROKE_TEXT: &str = "The text became shapes, one object per letter.";
pub const SIZE_RANGE: &str = "A text's size must stay between 1 and 500 mm.";
/// A rebuilt text whose outlines could not be read back (never expected).
pub const UNREADABLE: &str = "The outlines of the text could not be read back.";

/// What a build found out about the words.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    /// The characters the font has no letter for, each once, in order of
    /// first use.
    pub missing_chars: Vec<char>,
    /// How many letters are too wide for a centre line.
    pub wide_letters: u32,
    /// True when the face is a single-line pen font.
    pub single_line: bool,
    /// False when nothing is drawn: no ring and no line.
    pub has_paths: bool,
}

/// The settings a new text starts with: the ones of the last text made or
/// changed in this session, else the built-in ones.
#[derive(Debug, Clone, PartialEq)]
pub struct TextDefaults {
    pub font: FontId,
    pub size_mm: f64,
    pub letter_spacing_mm: f64,
    pub line_spacing: f64,
    pub align: Align,
    pub draw: Draw,
    pub join_letters: bool,
    pub trim: Trim,
}

impl Default for TextDefaults {
    /// IBM Plex Sans SemiBold at 10 mm, no letter spacing, line spacing 1,
    /// Left, Outline, touching letters joined, branches trimmed
    /// automatically.
    fn default() -> Self {
        Self {
            font: FontLibrary::default_font(),
            size_mm: 10.0,
            letter_spacing_mm: 0.0,
            line_spacing: 1.0,
            align: Align::Left,
            draw: Draw::Outline,
            join_letters: true,
            trim: Trim::Auto,
        }
    }
}

impl TextDefaults {
    /// The settings of `t`.
    pub fn of(t: &Text) -> Self {
        Self {
            font: t.font.clone(),
            size_mm: t.size_mm,
            letter_spacing_mm: t.letter_spacing_mm,
            line_spacing: t.line_spacing,
            align: t.align,
            draw: t.draw,
            join_letters: t.join_letters,
            trim: t.trim,
        }
    }
}

/// A font as people read it: `"{family} {style}"`.
pub fn font_name(f: &FontId) -> String {
    format!("{} {}", f.family, f.style)
}

/// A size within 1e-9 mm of a limit of [`SIZE_MM`] lands on it, so a
/// value that is only off by float maths is never refused. Everything else
/// stays as it is, and the range check stays exact.
pub fn snap_size(v: f64) -> f64 {
    let (lo, hi) = (*SIZE_MM.start(), *SIZE_MM.end());
    if (v - lo).abs() <= 1e-9 {
        lo
    } else if (v - hi).abs() <= 1e-9 {
        hi
    } else {
        v
    }
}

/// A letter spacing within 1e-9 mm of plus or minus `size` lands on it.
pub fn snap_spacing(v: f64, size: f64) -> f64 {
    if (v.abs() - size).abs() <= 1e-9 {
        size.copysign(v)
    } else {
        v
    }
}

/// The paths-only source of a text: closed `rings` and open `lines` (a
/// line that ends on its first point is a closed loop), in
/// page mm (y down), on the page `page`. Only `<svg>` and `<path>`, with
/// no id, class, title or comment, so the bytes never hold the word that
/// makes an import load the system fonts. With nothing to draw it is a
/// 1 mm page without paths.
pub fn svg(rings: &[Vec<[f64; 2]>], lines: &[Vec<[f64; 2]>], page: Rect) -> String {
    let page = if rings.is_empty() && lines.is_empty() {
        Rect::new(0.0, 0.0, 1.0, 1.0)
    } else {
        page
    };
    let mut svg = svg_header(page);
    push_rings(&mut svg, rings);
    push_lines(&mut svg, lines);
    svg.push_str(SVG_END);
    svg
}

/// The end of [`svg`].
pub(crate) const SVG_END: &str = "</svg>";

/// The start of [`svg`] for the page `page`, up to its first path.
pub(crate) fn svg_header(page: Rect) -> String {
    let (x0, y0, w, h) = (
        num(page.x0),
        num(page.y0),
        num(page.width()),
        num(page.height()),
    );
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="{x0} {y0} {w} {h}" fill="none" stroke="#000000" stroke-width="0.1">"##
    )
}

/// The paths of [`svg`] for the closed `rings`.
pub(crate) fn push_rings(svg: &mut String, rings: &[Vec<[f64; 2]>]) {
    for ring in rings {
        push_path(svg, ring, true);
    }
}

/// The paths of [`svg`] for the open `lines`.
pub(crate) fn push_lines(svg: &mut String, lines: &[Vec<[f64; 2]>]) {
    for line in lines {
        // A loop (its last point is its first) is written closed, so it
        // reads back and cuts as one closed path.
        match line.split_last() {
            Some((last, rest)) if rest.len() >= 3 && rest.first() == Some(last) => {
                push_path(svg, rest, true);
            }
            _ => push_path(svg, line, false),
        }
    }
}

fn push_path(svg: &mut String, points: &[[f64; 2]], close: bool) {
    if points.is_empty() {
        return;
    }
    svg.push_str(r#"<path d=""#);
    for (k, p) in points.iter().enumerate() {
        svg.push_str(if k == 0 { "M " } else { " L " });
        push_num(svg, p[0]);
        svg.push(' ');
        push_num(svg, p[1]);
    }
    svg.push_str(if close { r#" Z"/>"# } else { r#""/>"# });
}

/// Writes `v` as [`num`] does (6 decimals, no trailing zeros, never
/// `-0`), without a string of its own: a long text writes many of them on
/// every key.
fn push_num(out: &mut String, v: f64) {
    let scaled = (v * 1e6).round();
    if !scaled.is_finite() || scaled.abs() >= 1e15 {
        out.push_str(&num(v));
        return;
    }
    // Below 1e15 the cast is exact.
    let n = scaled as i64;
    if n == 0 {
        out.push('0');
        return;
    }
    if n < 0 {
        out.push('-');
    }
    let n = n.unsigned_abs();
    let (whole, mut frac) = (n / 1_000_000, n % 1_000_000);
    // The digits of `whole`, last first.
    let mut digits = [0u8; 20];
    let (mut k, mut w) = (0, whole);
    loop {
        digits[k] = b'0' + (w % 10) as u8;
        k += 1;
        w /= 10;
        if w == 0 {
            break;
        }
    }
    for d in digits[..k].iter().rev() {
        out.push(char::from(*d));
    }
    if frac == 0 {
        return;
    }
    let mut places = 6;
    while frac % 10 == 0 {
        frac /= 10;
        places -= 1;
    }
    out.push('.');
    let mut div = 10u64.pow(places - 1);
    while div > 0 {
        out.push(char::from(b'0' + (frac / div % 10) as u8));
        div /= 10;
    }
}

/// The command error for a refusal of [`rescale`]: [`STILL_LOOKING`] is
/// a wait, [`SIZE_RANGE`] a value out of range, anything else a failure.
pub fn rescale_error(why: &'static str) -> crate::session::CommandError {
    use crate::session::CommandError;
    if why == STILL_LOOKING {
        CommandError::Refused(why.into())
    } else if why == SIZE_RANGE {
        CommandError::InvalidParams(why.into())
    } else {
        CommandError::Failed(why.into())
    }
}

/// Changes the size of the text `o` by the factor `f`: its Size, letter
/// spacing and baseline take the factor, and its scale stays as it is, so
/// the Size the person reads stays true. The alignment point of the first
/// baseline stays where it is on the mat. With the font found the text is
/// set again at the new size (shaping does not depend on the size, so
/// nothing moves, and curves stay smooth). With the font missing the saved
/// geometry and its `text.svg` are scaled. An object that is no text is
/// left as it is, and so is a text that keeps its size.
///
/// # Errors
///
/// [`SIZE_RANGE`] for a size outside 1 to 500 mm (one within 1e-9 mm of a
/// limit lands on it), [`STILL_LOOKING`] while the fonts of this computer
/// are still loading and the font is not one of the shipped ones.
pub fn rescale(o: &mut Object, f: f64, lib: &FontLibrary) -> Result<(), &'static str> {
    let Some(old) = o.text.clone() else {
        return Ok(());
    };
    let size_mm = snap_size(old.size_mm * f);
    if !(f.is_finite() && f > 0.0 && SIZE_MM.contains(&size_mm)) {
        return Err(SIZE_RANGE);
    }
    // The same size: a text of an older FlatCraft keeps its lines.
    if size_mm == old.size_mm {
        return Ok(());
    }
    let t = Text {
        size_mm,
        letter_spacing_mm: snap_spacing(old.letter_spacing_mm * f, size_mm),
        baseline: [old.baseline[0] * f, old.baseline[1] * f],
        ..old.clone()
    };
    match lib.try_find(&old.font) {
        Lookup::Found(face) => build(o, t, &face).map(|_| ()).map_err(|_| UNREADABLE),
        Lookup::Loading => Err(STILL_LOOKING),
        Lookup::Missing => {
            // The saved geometry in the layout's mm, scaled about its 0,0
            // (the alignment point).
            let at = Vec2::new(old.baseline[0], old.baseline[1]);
            let (mut rings, mut lines) = (Vec::new(), Vec::new());
            for p in o.geometry.iter() {
                let mut c: Vec<[f64; 2]> = Vec::new();
                let mut done = |c: &mut Vec<[f64; 2]>, closed: bool| {
                    let c = std::mem::take(c);
                    if closed && c.len() >= 3 {
                        rings.push(c);
                    } else if c.len() >= 2 {
                        lines.push(c);
                    }
                };
                flatcraft_path::flatten::lines(p.path.elements().iter().copied(), 0.001, |el| {
                    match el {
                        kurbo::PathEl::MoveTo(q) => {
                            done(&mut c, false);
                            c.push([(q.x - at.x) * f, (q.y - at.y) * f]);
                        }
                        kurbo::PathEl::LineTo(q) => c.push([(q.x - at.x) * f, (q.y - at.y) * f]),
                        kurbo::PathEl::ClosePath => {
                            if c.len() > 1 && c.first() == c.last() {
                                c.pop();
                            }
                            done(&mut c, true);
                        }
                        kurbo::PathEl::QuadTo(..) | kurbo::PathEl::CurveTo(..) => {}
                    }
                });
                done(&mut c, false);
            }
            build::place(o, t, rings, lines).map_err(|_| UNREADABLE)
        }
    }
}

/// Maps the layout's mm (the first baseline's alignment point at 0,0,
/// y down) onto the mat.
pub fn layout_to_mat(o: &Object) -> Affine {
    layout_affine(&o.transform, o.local_bounds, o.text.as_ref())
}

/// [`layout_to_mat`] from the parts of an object: its transform, its
/// local bounds and its text (the window holds these, not the object).
/// The text's baseline is where the layout's 0,0 sits on its page; zero
/// for an object that is not a text (yet).
pub fn layout_affine(transform: &Transform, local_bounds: Rect, text: Option<&Text>) -> Affine {
    let baseline = text.map_or(Vec2::ZERO, |t| Vec2::new(t.baseline[0], t.baseline[1]));
    transform.affine(local_bounds) * Affine::translate(baseline)
}

/// Where the alignment point of the first baseline is on the mat.
pub fn anchor_on_mat(o: &Object) -> Point {
    layout_to_mat(o) * Point::ZERO
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_written_as_num_writes_them() {
        let pushed = |v: f64| {
            let mut s = String::new();
            push_num(&mut s, v);
            s
        };
        for (v, want) in [
            (0.0, "0"),
            (-0.0, "0"),
            (-0.0000001, "0"),
            (1.5, "1.5"),
            (-12.25, "-12.25"),
            (10.0, "10"),
            (0.000001, "0.000001"),
            (-0.00005, "-0.00005"),
            (123.4567891, "123.456789"),
            (1e20, "100000000000000000000"),
        ] {
            assert_eq!(pushed(v), want, "{v}");
            assert_eq!(num(v), want, "{v}");
        }
        // Everywhere else the same as `num`, but for a tie rounded the
        // other way.
        let mut v = -1234.5678;
        while v < 1234.5678 {
            let (a, b) = (pushed(v), num(v));
            if a != b {
                let (x, y): (f64, f64) = (a.parse().unwrap(), b.parse().unwrap());
                assert!((x - y).abs() <= 1.0000001e-6, "{v}: {a} {b}");
            }
            v += 0.0123457;
        }
    }

    #[test]
    fn sizes_near_a_limit_land_on_it() {
        assert_eq!(snap_size(1.0 - 1e-10), 1.0);
        assert_eq!(snap_size(500.0 + 1e-10), 500.0);
        assert_eq!(snap_size(0.99), 0.99);
        assert_eq!(snap_size(12.5), 12.5);
        assert_eq!(snap_spacing(-10.0 - 1e-12, 10.0), -10.0);
        assert_eq!(snap_spacing(10.0 + 1e-12, 10.0), 10.0);
        assert_eq!(snap_spacing(3.0, 10.0), 3.0);
    }

    #[test]
    fn a_refused_resize_says_whose_fault_it_is() {
        use crate::session::CommandError;
        assert!(matches!(
            rescale_error(STILL_LOOKING),
            CommandError::Refused(_)
        ));
        assert!(matches!(
            rescale_error(SIZE_RANGE),
            CommandError::InvalidParams(_)
        ));
        assert!(matches!(rescale_error(UNREADABLE), CommandError::Failed(_)));
    }

    #[test]
    fn a_loop_is_written_closed() {
        let s = svg(
            &[],
            &[
                vec![[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 1.0]],
                vec![[0.5, 0.5], [3.0, 0.5], [0.5, 0.5]],
            ],
            Rect::new(0.0, 0.0, 4.0, 3.0),
        );
        assert!(s.contains(r#"<path d="M 1 1 L 2 1 L 2 2 Z"/>"#), "{s}");
        // A stroke there and back is no loop.
        assert!(
            s.contains(r#"<path d="M 0.5 0.5 L 3 0.5 L 0.5 0.5"/>"#),
            "{s}"
        );
    }

    #[test]
    fn an_empty_text_is_a_small_page() {
        let s = svg(&[], &[], Rect::new(0.0, 0.0, 50.0, 20.0));
        assert_eq!(
            s,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="1mm" height="1mm" viewBox="0 0 1 1" fill="none" stroke="#000000" stroke-width="0.1"></svg>"##
        );
        let s = svg(
            &[vec![[1.0, 1.0], [2.0, 1.0], [2.0, 2.0]]],
            &[vec![[0.5, 0.5], [3.0, 0.5]]],
            Rect::new(0.0, 0.0, 4.0, 3.0),
        );
        assert!(s.contains(r#"<path d="M 1 1 L 2 1 L 2 2 Z"/>"#), "{s}");
        assert!(s.contains(r#"<path d="M 0.5 0.5 L 3 0.5"/>"#), "{s}");
        assert!(!s.contains("text"));
    }
}
