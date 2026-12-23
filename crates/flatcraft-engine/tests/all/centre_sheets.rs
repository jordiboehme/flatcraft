//! Inspection sheets of centre lines: the common characters of a few
//! fonts of clearly different styles, each letter's outline in light grey
//! and its centre line in a strong colour, one PNG per font. Not a check:
//! a person looks at the sheets. Ignored by default; run it with
//!
//! ```sh
//! FLATCRAFT_CENTRE_SHEETS=/some/folder cargo test -p flatcraft-engine \
//!     --test all centre_sheets:: -- --ignored --nocapture
//! ```
//!
//! It reads the fonts of this computer from the usual folders and skips
//! every font that is not there, so it runs anywhere (the shipped IBM Plex
//! faces are always drawn).

use std::path::{Path, PathBuf};

use flatcraft_core::text::Trim;
use flatcraft_engine::text::centre::{GlyphLine, centre_line};
use flatcraft_import::text::layout::{cap_units, glyph_outline};
use flatcraft_import::text::library::{Face, FontLibrary, Lookup};
use flatcraft_import::text::testing::fixture_font;
use kurbo::{BezPath, PathEl, Shape as _};
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// The characters of a sheet.
const LATIN: &str =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789&?!@%.,;:'\"()-/äöüéß";

/// Family and style of each font drawn, a humanist sans first.
const FONTS: &[(&str, &str)] = &[
    ("IBM Plex Sans", "SemiBold"),
    ("IBM Plex Sans", "Regular"),
    ("Gill Sans", "Regular"),
    ("Futura", "Medium"),
    ("Helvetica", "Regular"),
    ("Georgia", "Regular"),
    ("American Typewriter", "Regular"),
    ("Arial Narrow", "Regular"),
    ("Arial Black", "Regular"),
    ("Menlo", "Regular"),
    ("Bradley Hand", "Bold"),
    ("Bebas Neue", "Regular"),
    ("Copperplate", "Regular"),
];

/// Sheet width, cap height and margin, pixels.
const WIDTH: f64 = 2000.0;
const CAP_PX: f64 = 120.0;
const MARGIN: f64 = 40.0;

fn face_of(lib: &FontLibrary, family: &str, style: &str) -> Option<Face> {
    let families = lib.families_now();
    let entry = families
        .iter()
        .find(|f| f.name == family)?
        .styles
        .iter()
        .find(|s| s.id.style == style)?
        .clone();
    match lib.try_find(&entry.id) {
        Lookup::Found(face) => Some(face),
        _ => None,
    }
}

/// `path` (font units, y up) into a tiny-skia path, placed by `at`.
fn skia(path: &BezPath, at: impl Fn(kurbo::Point) -> (f32, f32)) -> Option<tiny_skia::Path> {
    let mut pb = PathBuilder::new();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                let (x, y) = at(p);
                pb.move_to(x, y);
            }
            PathEl::LineTo(p) => {
                let (x, y) = at(p);
                pb.line_to(x, y);
            }
            PathEl::QuadTo(a, p) => {
                let ((ax, ay), (x, y)) = (at(a), at(p));
                pb.quad_to(ax, ay, x, y);
            }
            PathEl::CurveTo(a, b, p) => {
                let ((ax, ay), (bx, by), (x, y)) = (at(a), at(b), at(p));
                pb.cubic_to(ax, ay, bx, by, x, y);
            }
            PathEl::ClosePath => pb.close(),
        }
    }
    pb.finish()
}

fn paint(r: u8, g: u8, b: u8) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(Color::from_rgba8(r, g, b, 255));
    p.anti_alias = true;
    p
}

/// Writes `title` with `label` (Plex) at the top-left of `pixmap`.
fn title(pixmap: &mut Pixmap, label: &Face, text: &str) {
    let cap = cap_units(label);
    let s = 28.0 / cap;
    let mut x = MARGIN;
    let base = MARGIN + 28.0;
    for c in text.chars() {
        let Some(gid) = label.font.charmap().map_unicode(c) else {
            continue;
        };
        let Some(o) = glyph_outline(label, gid.to_u32()) else {
            x += 9.0;
            continue;
        };
        let b = o.bounding_box();
        let left = x - b.x0 * s;
        if let Some(p) = skia(&o, |p| ((left + p.x * s) as f32, (base - p.y * s) as f32)) {
            pixmap.fill_path(
                &p,
                &paint(0, 0, 0),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        x += b.width() * s + 3.0;
    }
}

/// One sheet: every character of `chars` in `face`.
/// Returns the ends of the open lines, one row per line (font, character,
/// both ends in font units, length), so two runs can be compared.
fn sheet(face: &Face, label: &Face, name: &str, chars: &str, out: &Path) -> String {
    let mut ends = String::new();
    let cap = cap_units(face);
    let s = CAP_PX / cap;
    let row = CAP_PX * 2.0;
    // Lay out first, to know the height.
    let mut placed: Vec<(char, u32, f64, f64)> = Vec::new();
    let (mut x, mut y) = (MARGIN, MARGIN + 60.0 + CAP_PX * 1.3);
    for c in chars.chars() {
        let Some(gid) = face.font.charmap().map_unicode(c) else {
            continue;
        };
        let gid = gid.to_u32();
        let Some(o) = glyph_outline(face, gid) else {
            continue;
        };
        let b = o.bounding_box();
        let w = b.width() * s + 36.0;
        if x + w > WIDTH - MARGIN {
            x = MARGIN;
            y += row;
        }
        placed.push((c, gid, x - b.x0 * s + 18.0, y));
        x += w;
    }
    let height = y + CAP_PX * 0.7 + MARGIN;
    let mut pixmap = Pixmap::new(WIDTH as u32, height as u32).expect("a pixmap");
    pixmap.fill(Color::WHITE);
    title(&mut pixmap, label, name);
    let grey = paint(205, 205, 205);
    let line = paint(214, 0, 90);
    let stroke = Stroke {
        width: 2.5,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Stroke::default()
    };
    for &(c, gid, ox, base) in &placed {
        let at = |p: kurbo::Point| ((ox + p.x * s) as f32, (base - p.y * s) as f32);
        if let Some(o) = glyph_outline(face, gid)
            && let Some(p) = skia(&o, at)
        {
            pixmap.fill_path(&p, &grey, FillRule::Winding, Transform::identity(), None);
        }
        match centre_line(face, gid, Trim::Auto, cap) {
            GlyphLine::Lines(lines) => {
                for l in lines {
                    if l.first() != l.last() {
                        let (a, z) = (l[0], l[l.len() - 1]);
                        let long: f64 = l
                            .windows(2)
                            .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                            .sum();
                        ends += &format!(
                            "{name}\t{c}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{long:.1}\n",
                            a[0], a[1], z[0], z[1]
                        );
                    }
                    let mut path = BezPath::new();
                    path.move_to((l[0][0], l[0][1]));
                    for q in &l[1..] {
                        path.line_to((q[0], q[1]));
                    }
                    if let Some(p) = skia(&path, at) {
                        pixmap.stroke_path(&p, &line, &stroke, Transform::identity(), None);
                    }
                    // The ends as dots.
                    for e in [l[0], l[l.len() - 1]] {
                        let (ex, ey) = at(kurbo::Point::new(e[0], e[1]));
                        if let Some(r) = Rect::from_xywh(ex - 3.0, ey - 3.0, 6.0, 6.0) {
                            pixmap.fill_rect(r, &paint(0, 90, 200), Transform::identity(), None);
                        }
                    }
                }
            }
            GlyphLine::Wide => {
                if let Some(r) = Rect::from_xywh(ox as f32, (base - CAP_PX) as f32, 8.0, 8.0) {
                    pixmap.fill_rect(r, &paint(255, 140, 0), Transform::identity(), None);
                }
            }
        }
    }
    let file = out.join(format!("{}.png", name.replace(' ', "-")));
    pixmap.save_png(&file).expect("the sheet is written");
    eprintln!("wrote {}", file.display());
    ends
}

#[test]
#[ignore = "draws inspection sheets from this computer's fonts; run by hand"]
fn centre_line_sheets() {
    let out = std::env::var_os("FLATCRAFT_CENTRE_SHEETS")
        .map_or_else(|| std::env::temp_dir().join("centre-sheets"), PathBuf::from);
    std::fs::create_dir_all(&out).expect("the sheet folder");
    let mut dirs = vec![
        PathBuf::from("/System/Library/Fonts"),
        PathBuf::from("/Library/Fonts"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(Path::new(&home).join("Library/Fonts"));
    }
    dirs.retain(|d| d.is_dir());
    let lib = FontLibrary::fixed_dirs(dirs);
    let mut ends = String::new();
    let label = face_of(&lib, "IBM Plex Sans", "Regular").expect("the shipped Plex");
    for (family, style) in FONTS {
        match face_of(&lib, family, style) {
            Some(face) => ends += &sheet(&face, &label, &format!("{family} {style}"), LATIN, &out),
            None => eprintln!("{family} {style}: not on this computer, skipped"),
        }
    }
    // The words of the website's text shot, in the default font.
    let semibold = face_of(&lib, "IBM Plex Sans", "SemiBold").expect("the shipped Plex");
    ends += &sheet(
        &semibold,
        &label,
        "Words Hello lil Text",
        "HellolilText",
        &out,
    );
    // The bundled test faces of other scripts.
    for (file, name, chars) in [
        (
            "IBMPlexSansHebrew-Regular.ttf",
            "IBM Plex Sans Hebrew Regular",
            "אבגדהוזחטיכלמנסעפצקרשתךםןףץ",
        ),
        (
            "IBMPlexSansArabic-Regular.ttf",
            "IBM Plex Sans Arabic Regular",
            "ابتثجحخدذرزسشصضطظعغفقكلمنهوي٠١٢٣٤٥٦٧٨٩",
        ),
    ] {
        let lib = FontLibrary::fixed(vec![fixture_font(file)]);
        let families = lib.families_now();
        let Some(id) = families
            .iter()
            .flat_map(|f| f.styles.iter())
            .find(|s| s.id.family != "IBM Plex Sans")
            .map(|s| s.id.clone())
        else {
            continue;
        };
        if let Lookup::Found(face) = lib.try_find(&id) {
            ends += &sheet(&face, &label, name, chars, &out);
        }
    }
    std::fs::write(out.join("ends.tsv"), ends).expect("the ends are written");
}
