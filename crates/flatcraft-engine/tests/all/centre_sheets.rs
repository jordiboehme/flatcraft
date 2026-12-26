//! Inspection sheets of centre lines: the common characters of a few
//! fonts of clearly different styles, each letter's outline in light grey
//! and its centre line in a strong colour, one PNG per font. Above each row
//! is the line of the skeletons (blue), as FlatCraft drew it up to 0.4.0,
//! below it today's line (red). A letter that keeps the old line has an
//! orange bar under it and is listed in `kept.tsv`. Not a check: a person
//! looks at the sheets. Ignored by default; run it with
//!
//! ```sh
//! FLATCRAFT_CENTRE_SHEETS=/some/folder cargo nextest run --workspace \
//!     --locked --run-ignored only -E 'test(/centre_sheets::/)'
//! ```
//!
//! `FONTS` picks some of the fonts, by the beginning of their name, with
//! commas between them: `FONTS="Georgia,IBM Plex Sans Regular"`. Runs for
//! different fonts can go side by side, each into its own folder.
//!
//! It reads the fonts of this computer from the usual folders and skips
//! every font that is not there, so it runs anywhere (the shipped IBM Plex
//! faces are always drawn).

use std::path::{Path, PathBuf};

use flatcraft_core::text::Trim;
use flatcraft_engine::text::centre::{GlyphLine, centre_line, kept_old, skeleton_line};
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
    ("Times New Roman", "Regular"),
    ("Verdana", "Regular"),
    ("Avenir", "Roman"),
    ("Courier New", "Regular"),
    ("Palatino", "Regular"),
    ("Comic Sans MS", "Regular"),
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

/// What the sheets say in words, one row each.
#[derive(Default)]
struct Notes {
    /// The ends of the open lines of today (font, character, both ends in
    /// font units, length), so two runs can be compared.
    ends: String,
    /// The letters that keep the old line (font, character).
    kept: String,
}

/// Where a glyph lies on the sheet: its own 0,0 in pixels.
#[derive(Clone, Copy)]
struct Place {
    gid: u32,
    x: f64,
    base: f64,
}

/// Draws the glyph at `place` in grey with `line` in the colour of `ink`,
/// `s` pixels per font unit.
fn letter(pixmap: &mut Pixmap, face: &Face, place: Place, s: f64, line: &GlyphLine, ink: &Paint) {
    let at = |p: kurbo::Point| ((place.x + p.x * s) as f32, (place.base - p.y * s) as f32);
    let still = Transform::identity();
    if let Some(o) = glyph_outline(face, place.gid)
        && let Some(p) = skia(&o, at)
    {
        let grey = paint(205, 205, 205);
        pixmap.fill_path(&p, &grey, FillRule::Winding, still, None);
    }
    let stroke = Stroke {
        width: 2.5,
        line_cap: tiny_skia::LineCap::Round,
        line_join: tiny_skia::LineJoin::Round,
        ..Stroke::default()
    };
    let GlyphLine::Lines(lines) = line else {
        let (x, y) = (place.x as f32, (place.base - CAP_PX) as f32);
        if let Some(r) = Rect::from_xywh(x, y, 8.0, 8.0) {
            pixmap.fill_rect(r, &paint(255, 140, 0), still, None);
        }
        return;
    };
    for l in lines {
        let mut path = BezPath::new();
        path.move_to((l[0][0], l[0][1]));
        for q in &l[1..] {
            path.line_to((q[0], q[1]));
        }
        if let Some(p) = skia(&path, at) {
            pixmap.stroke_path(&p, ink, &stroke, still, None);
        }
        // The ends as dots.
        for e in [l[0], l[l.len() - 1]] {
            let (x, y) = at(kurbo::Point::new(e[0], e[1]));
            if let Some(r) = Rect::from_xywh(x - 3.0, y - 3.0, 6.0, 6.0) {
                pixmap.fill_rect(r, &paint(0, 0, 0), still, None);
            }
        }
    }
}

/// One sheet: every character of `chars` in `face`, before and after.
fn sheet(face: &Face, label: &Face, name: &str, chars: &str, out: &Path, notes: &mut Notes) {
    let cap = cap_units(face);
    let s = CAP_PX / cap;
    // From the old line to the new one, and to the next pair.
    let below = CAP_PX * 1.7;
    let row = below * 2.0 + CAP_PX * 0.4;
    // Lay out first, to know the height.
    let mut placed: Vec<(char, Place, f64)> = Vec::new();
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
        let place = Place {
            gid,
            x: x - b.x0 * s + 18.0,
            base: y,
        };
        placed.push((c, place, b.width() * s));
        x += w;
    }
    let height = y + below + CAP_PX * 0.7 + MARGIN;
    let mut pixmap = Pixmap::new(WIDTH as u32, height as u32).expect("a pixmap");
    pixmap.fill(Color::WHITE);
    title(&mut pixmap, label, name);
    let (old, new) = (paint(0, 90, 200), paint(214, 0, 90));
    for &(c, place, wide) in &placed {
        let before = skeleton_line(face, place.gid, Trim::Auto, cap);
        letter(&mut pixmap, face, place, s, &before, &old);
        let base = place.base + below;
        let after = centre_line(face, place.gid, Trim::Auto, cap);
        letter(&mut pixmap, face, Place { base, ..place }, s, &after, &new);
        if kept_old(face, place.gid, Trim::Auto, cap) {
            notes.kept += &format!("{name}\t{c}\n");
            let x = placed_left(face, place, s);
            let y = base + CAP_PX * 0.5;
            if let Some(r) = Rect::from_xywh(x as f32, y as f32, wide.max(4.0) as f32, 6.0) {
                pixmap.fill_rect(r, &paint(255, 140, 0), Transform::identity(), None);
            }
        }
        if let GlyphLine::Lines(lines) = &after {
            for l in lines.iter().filter(|l| l.first() != l.last()) {
                let (a, z) = (l[0], l[l.len() - 1]);
                let ways = l.windows(2);
                let long: f64 = ways
                    .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
                    .sum();
                notes.ends += &format!(
                    "{name}\t{c}\t{:.1}\t{:.1}\t{:.1}\t{:.1}\t{long:.1}\n",
                    a[0], a[1], z[0], z[1]
                );
            }
        }
    }
    let file = out.join(format!("{}.png", name.replace(' ', "-")));
    pixmap.save_png(&file).expect("the sheet is written");
    eprintln!("wrote {}", file.display());
}

/// The left edge of the glyph at `place`, pixels.
fn placed_left(face: &Face, place: Place, s: f64) -> f64 {
    glyph_outline(face, place.gid).map_or(place.x, |o| place.x + o.bounding_box().x0 * s)
}

/// Whether the sheet `name` is asked for: `FONTS` holds the beginnings of
/// names, and without it all are.
fn is_asked(fonts: Option<&str>, name: &str) -> bool {
    let asked = |f: &str| !f.trim().is_empty() && name.starts_with(f.trim());
    fonts.is_none_or(|all| all.split(',').any(asked))
}

#[test]
fn fonts_are_picked_by_the_beginning_of_their_name() {
    assert!(is_asked(None, "Georgia Regular"));
    let some = Some("Georgia, IBM Plex Sans Regular,");
    assert!(is_asked(some, "Georgia Regular"));
    assert!(is_asked(some, "IBM Plex Sans Regular"));
    assert!(!is_asked(some, "IBM Plex Sans SemiBold"));
    assert!(!is_asked(Some(""), "Georgia Regular"));
}

/// Three letters whose new line is worse than the one of 0.4.0: a bent leg,
/// a kinked stem and a corner in a round foot. Only where the fonts are; the
/// shapes with these faults are tested with the checks.
#[test]
fn letters_the_new_rules_spoil_keep_their_line() {
    let system = Path::new("/System/Library/Fonts");
    for (file, family, style, kept, new) in [
        ("Supplemental/Arial.ttf", "Arial", "Regular", 'W', "VMNXw"),
        (
            "ヒラギノ角ゴシック W4.ttc",
            "Hiragino Sans",
            "W4",
            'M',
            "VEHT",
        ),
        ("Menlo.ttc", "Menlo", "Bold Italic", 'l', "LEHT"),
    ] {
        let font = system.join(file);
        if !font.is_file() {
            eprintln!("{family} {style}: not on this computer, skipped");
            continue;
        }
        // Alone in a folder, so that no other font is read.
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::copy(font, dir.path().join("font.ttc")).expect("a copy of the font");
        let lib = FontLibrary::fixed_dirs(vec![dir.path().to_path_buf()]);
        let face = face_of(&lib, family, style);
        let face = face.unwrap_or_else(|| panic!("no {family} {style} in {file}"));
        let keeps = |c: char| {
            let gid = face.font.charmap().map_unicode(c).expect("the letter");
            kept_old(&face, gid.to_u32(), Trim::Auto, cap_units(&face))
        };
        assert!(keeps(kept), "{kept} of {family} {style}");
        for c in new.chars() {
            assert!(!keeps(c), "{c} of {family} {style}");
        }
    }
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
    let fonts = std::env::var("FONTS").ok();
    let asked = |name: &str| is_asked(fonts.as_deref(), name);
    let mut notes = Notes::default();
    let label = face_of(&lib, "IBM Plex Sans", "Regular").expect("the shipped Plex");
    for (family, style) in FONTS {
        let name = format!("{family} {style}");
        if !asked(&name) {
            continue;
        }
        match face_of(&lib, family, style) {
            Some(face) => sheet(&face, &label, &name, LATIN, &out, &mut notes),
            None => eprintln!("{name}: not on this computer, skipped"),
        }
    }
    // The words of the website's text shot, in the default font.
    let words = "Words Hello lil Text";
    if asked(words) {
        let semibold = face_of(&lib, "IBM Plex Sans", "SemiBold").expect("the shipped Plex");
        sheet(&semibold, &label, words, "HellolilText", &out, &mut notes);
    }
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
        if !asked(name) {
            continue;
        }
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
            sheet(&face, &label, name, chars, &out, &mut notes);
        }
    }
    std::fs::write(out.join("ends.tsv"), notes.ends).expect("the ends are written");
    std::fs::write(out.join("kept.tsv"), notes.kept).expect("the kept letters are written");
}
