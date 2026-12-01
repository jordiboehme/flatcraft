//! The test patterns: what to cut on a real machine to check force,
//! blade offset, overcut, small details, scale and mirroring, and the
//! guide that says how to read them.
//!
//! Two layouts:
//! - [`SheetLayout::Square`]: the full sheet, 280 x 280 mm, so it fits
//!   inside the cutting area of the 12x12 inch mat (294.8 mm). Every test,
//!   10 mm apart and 10 mm from the border.
//! - [`SheetLayout::Strip`]: the usual check before a job. It spans the
//!   cutting width (at least [`STRIP_MIN_MM`]) and is short, with the
//!   tests that matter most. The tests keep their size at every width;
//!   only the room between them grows.
//!
//! Every test is numbered: its number is cut as small digits (about
//! [`NUMBER_MM`] high) left of it, and [`GUIDE`] says what to look at for
//! each number. The numbers are the same in both layouts: the strip holds
//! tests 1 to 6, the square sheet all of them.
//!
//! Every part is one `<g id>` group, which the importer keeps as
//! `CutPath.label`: `flatcraft-sheet-<number>-<part>`, and
//! `flatcraft-sheet-<number>-number` for the digits. The digits and letters
//! are outlines of IBM Plex Sans, made when the sheet is made, so the SVG
//! holds paths only and needs no font.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::{Mutex, OnceLock};

use flatcraft_core::geometry::CutPath;
use kurbo::{Affine, BezPath, PathEl, Rect, Shape};

/// Page size of the square sheet, mm.
pub const SHEET_MM: f64 = 280.0;
/// The narrowest strip, mm: it fits an A4 sheet in portrait.
pub const STRIP_MIN_MM: f64 = 200.0;
/// The tallest the strip may get, mm.
pub const STRIP_MAX_HEIGHT_MM: f64 = 100.0;

/// Name of the object `tools.test_patterns` adds for the square sheet.
pub const SHEET_NAME: &str = "Test patterns";
/// Name of the object with the square of the overcut pair that is cut
/// without overcut.
pub const NO_OVERCUT_NAME: &str = "Test patterns, no overcut";
/// Name of the object `tools.test_patterns` adds for the strip.
pub const STRIP_NAME: &str = "Test strip";

/// The start of every label of the sheet's paths.
pub const SHEET_LABEL_PREFIX: &str = "flatcraft-sheet-";
/// The label part of the square of the overcut pair cut without overcut.
pub const NO_OVERCUT_PART: &str = "overcut-0";

/// Height of the digits next to each test, mm.
pub const NUMBER_MM: f64 = 4.0;
/// Room between a test's number and the test, mm.
const NUMBER_GAP_MM: f64 = 2.0;

/// The smallest room between two tests of the square sheet, and between a
/// test and the sheet's border, mm.
pub const SQUARE_GAP_MM: f64 = 10.0;
/// The same on the strip, mm.
pub const STRIP_GAP_MM: f64 = 5.0;
/// Room between the strip's tests and its border, mm.
const STRIP_MARGIN_MM: f64 = 4.0;

/// Apex angles of the V tips of the square sheet, degrees.
pub const TIP_ANGLES: [u32; 8] = [15, 30, 45, 60, 90, 120, 150, 170];
/// Apex angles of the V tips of the strip, degrees.
pub const STRIP_TIP_ANGLES: [u32; 4] = [30, 60, 90, 120];
/// Leg length of a V tip, mm.
const TIP_LEG_MM: f64 = 20.0;
/// Circle radii, mm.
const CIRCLE_RADII: [f64; 6] = [0.5, 1.0, 2.0, 5.0, 10.0, 25.0];

/// Side of each square of the peel test, mm.
pub const PEEL_SQUARE_MM: f64 = 20.0;
/// Size of the triangle in the first peel square (its base and height), mm.
pub const PEEL_TRIANGLE_MM: f64 = 10.0;
/// Diameter of the circle in the second peel square, mm.
pub const PEEL_CIRCLE_MM: f64 = 12.0;
/// Room between the two peel squares, mm.
const PEEL_GAP_MM: f64 = 5.0;
/// Width of the peel test (and of the test shape), mm.
pub const PEEL_WIDTH_MM: f64 = 2.0 * PEEL_SQUARE_MM + PEEL_GAP_MM;

/// Side of the offset test's square, mm.
pub const OFFSET_SQUARE_MM: f64 = 30.0;
/// Diameter of the offset test's circle, mm.
pub const OFFSET_CIRCLE_MM: f64 = 25.0;
/// Width of the closing star (tip to tip), mm.
pub const STAR_MM: f64 = 40.0;
/// Radius of the star's inner corners, mm.
const STAR_INNER_MM: f64 = 8.0;

/// Widths of the slits and bars, mm.
pub const DETAIL_WIDTHS: [f64; 5] = [0.3, 0.5, 0.75, 1.0, 1.5];
/// Sizes of the islands, mm.
pub const ISLAND_SIZES: [f64; 4] = [5.0, 3.0, 2.0, 1.0];
/// The frame around the islands, mm.
pub const ISLAND_FRAME_MM: f64 = 15.0;
/// Letter heights of the square sheet, mm.
pub const LETTER_HEIGHTS: [f64; 4] = [4.0, 6.0, 8.0, 10.0];
/// Letter heights of the strip, mm.
pub const STRIP_LETTER_HEIGHTS: [f64; 2] = [4.0, 6.0];
/// The letters cut at each height: a counter, a round and a descender.
const LETTERS: &str = "Ag";

/// Side of the overcut pair's squares, mm.
pub const OVERCUT_SQUARE_MM: f64 = 25.0;

/// Name of the object `tools.test_shape` adds.
pub const TEST_SHAPE_NAME: &str = "Test shape";
/// The group id (and so the path label) of the test shape's paths. It
/// tells the test shape from an object the person named "Test shape".
pub const TEST_SHAPE_LABEL: &str = "flatcraft-test-shape";

/// Which test sheet to make.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SheetLayout {
    /// The full sheet, 280 x 280 mm, with every test.
    #[default]
    Square,
    /// A short strip across the material with the main tests.
    Strip,
}

impl SheetLayout {
    /// The numbers of the tests on this layout.
    pub fn tests(self) -> &'static [u8] {
        match self {
            SheetLayout::Square => &[1, 2, 3, 4, 5, 6, 7, 8, 9],
            SheetLayout::Strip => &[1, 2, 3, 4, 5, 6],
        }
    }

    /// The name of the object it is added as.
    pub fn name(self) -> &'static str {
        match self {
            SheetLayout::Square => SHEET_NAME,
            SheetLayout::Strip => STRIP_NAME,
        }
    }
}

// ---------------------------------------------------------------- shapes

/// One thing to draw: a path, or a circle (drawn as `<circle>`, so its
/// size stays exact).
#[derive(Debug, Clone)]
enum Mark {
    Path(BezPath),
    Circle(kurbo::Point, f64),
}

impl Mark {
    fn bounds(&self) -> Rect {
        match self {
            Mark::Path(p) => p.bounding_box(),
            Mark::Circle(c, r) => Rect::new(c.x - r, c.y - r, c.x + r, c.y + r),
        }
    }

    fn moved(&self, dx: f64, dy: f64) -> Mark {
        match self {
            Mark::Path(p) => Mark::Path(Affine::translate((dx, dy)) * p.clone()),
            Mark::Circle(c, r) => Mark::Circle(*c + kurbo::Vec2::new(dx, dy), *r),
        }
    }
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> Mark {
    let mut p = BezPath::new();
    p.move_to((x, y));
    p.line_to((x + w, y));
    p.line_to((x + w, y + h));
    p.line_to((x, y + h));
    p.close_path();
    Mark::Path(p)
}

fn polygon(points: &[(f64, f64)]) -> Mark {
    let mut p = BezPath::new();
    p.move_to(points[0]);
    for q in &points[1..] {
        p.line_to(*q);
    }
    p.close_path();
    Mark::Path(p)
}

fn line(from: (f64, f64), to: (f64, f64)) -> Mark {
    let mut p = BezPath::new();
    p.move_to(from);
    p.line_to(to);
    Mark::Path(p)
}

/// A labelled part of a test, in the test's own coordinates.
#[derive(Debug, Clone)]
struct Part {
    label: String,
    marks: Vec<Mark>,
}

fn part(label: impl Into<String>, marks: Vec<Mark>) -> Part {
    Part {
        label: label.into(),
        marks,
    }
}

fn bounds_of(marks: &[Mark]) -> Rect {
    marks
        .iter()
        .map(Mark::bounds)
        .reduce(|a, b| a.union(b))
        .unwrap_or(Rect::ZERO)
}

/// A test: its number and parts, laid out from (0, 0).
#[derive(Debug, Clone)]
struct Test {
    number: u8,
    parts: Vec<Part>,
}

impl Test {
    fn bounds(&self) -> Rect {
        self.parts
            .iter()
            .map(|p| bounds_of(&p.marks))
            .reduce(|a, b| a.union(b))
            .unwrap_or(Rect::ZERO)
    }
}

// ---------------------------------------------------------------- outlines

/// The outline of `text` in IBM Plex Sans with capitals `cap_mm` high, its
/// ink box starting at (0, 0) (the top of the capitals, or of the digits).
fn outline(text: &str, cap_mm: f64) -> Vec<BezPath> {
    type Cache = Mutex<BTreeMap<(String, u64), Vec<BezPath>>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let key = (text.to_string(), cap_mm.to_bits());
    let cache = CACHE.get_or_init(Default::default);
    if let Some(found) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return found.clone();
    }
    let ratio = cap_ratio();
    let paths = set(text, cap_mm / ratio);
    // Top of the capitals: the top of an "H" set the same way.
    let top = bounds_paths(&set("H", cap_mm / ratio)).y0;
    let left = bounds_paths(&paths).x0;
    let out: Vec<BezPath> = paths
        .into_iter()
        .map(|p| Affine::translate((-left, -top)) * p)
        .collect();
    cache
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, out.clone());
    out
}

/// The capital height of IBM Plex Sans per mm of font size.
fn cap_ratio() -> f64 {
    static RATIO: OnceLock<f64> = OnceLock::new();
    *RATIO.get_or_init(|| bounds_paths(&set("H", 100.0)).height() / 100.0)
}

/// `text` set in IBM Plex Sans at `size_mm`, on a baseline at y 100 mm.
fn set(text: &str, size_mm: f64) -> Vec<BezPath> {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400mm" height="200mm" viewBox="0 0 400 200"><text x="10" y="100" font-family="IBM Plex Sans" font-size="{size_mm}">{text}</text></svg>"#
    );
    flatcraft_import::svg::import_svg(svg.as_bytes(), flatcraft_import::fonts::plex_fonts())
        .map(|i| i.paths.into_iter().map(|p: CutPath| p.path).collect())
        .unwrap_or_default()
}

fn bounds_paths(paths: &[BezPath]) -> Rect {
    paths
        .iter()
        .map(Shape::bounding_box)
        .reduce(|a, b| a.union(b))
        .unwrap_or(Rect::ZERO)
}

fn number_marks(n: u8) -> Vec<Mark> {
    outline(&n.to_string(), NUMBER_MM)
        .into_iter()
        .map(Mark::Path)
        .collect()
}

// ---------------------------------------------------------------- the tests

/// The peel test, from (0, 0): a square with a triangle inside, then a
/// square with a circle inside.
fn peel_marks() -> Vec<Mark> {
    let s = PEEL_SQUARE_MM;
    let t = PEEL_TRIANGLE_MM;
    let inset = (s - t) / 2.0;
    let x2 = s + PEEL_GAP_MM;
    vec![
        rect(0.0, 0.0, s, s),
        polygon(&[(s / 2.0, inset), (s - inset, s - inset), (inset, s - inset)]),
        rect(x2, 0.0, s, s),
        Mark::Circle(
            kurbo::Point::new(x2 + s / 2.0, s / 2.0),
            PEEL_CIRCLE_MM / 2.0,
        ),
    ]
}

fn peel() -> Test {
    Test {
        number: 1,
        parts: vec![part("peel", peel_marks())],
    }
}

/// The closing star: 8 tips around (`cx`, `cy`), one closed ring that
/// starts and ends at the top tip.
fn star(cx: f64, cy: f64) -> Mark {
    let r = STAR_MM / 2.0;
    let points: Vec<(f64, f64)> = (0..16)
        .map(|i| {
            let a = -std::f64::consts::FRAC_PI_2 + f64::from(i) * std::f64::consts::PI / 8.0;
            let rad = if i % 2 == 0 { r } else { STAR_INNER_MM };
            (cx + rad * a.cos(), cy + rad * a.sin())
        })
        .collect();
    polygon(&points)
}

fn offset_closure() -> Test {
    let h = STAR_MM;
    let sq = OFFSET_SQUARE_MM;
    let c = OFFSET_CIRCLE_MM;
    let gap = 5.0;
    let circle_x = sq + gap + c / 2.0;
    let star_x = sq + gap + c + gap + STAR_MM / 2.0;
    Test {
        number: 2,
        parts: vec![part(
            "offset",
            vec![
                rect(0.0, (h - sq) / 2.0, sq, sq),
                Mark::Circle(kurbo::Point::new(circle_x, h / 2.0), c / 2.0),
                star(star_x, h / 2.0),
            ],
        )],
    }
}

/// Slits in a frame: holes 10 mm long.
fn slits() -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut x = 2.0;
    for w in DETAIL_WIDTHS {
        marks.push(rect(x, 2.0, w, 10.0));
        x += w + 2.0;
    }
    let mut out = vec![rect(0.0, 0.0, x, 14.0)];
    out.extend(marks);
    out
}

/// Bars: thin strips 10 mm long, standing on their own.
fn bars() -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut x = 0.0;
    for w in DETAIL_WIDTHS {
        marks.push(rect(x, 2.0, w, 10.0));
        x += w + 2.0;
    }
    marks
}

/// Islands: small squares in the middle of a 1 mm frame.
fn islands() -> Vec<Mark> {
    let f = ISLAND_FRAME_MM;
    let mut marks = vec![rect(0.0, 0.0, f, f), rect(1.0, 1.0, f - 2.0, f - 2.0)];
    let cell = (f - 2.0) / 2.0;
    for (i, s) in ISLAND_SIZES.iter().enumerate() {
        let cx = 1.0 + cell * (i % 2) as f64 + cell / 2.0;
        let cy = 1.0 + cell * (i / 2) as f64 + cell / 2.0;
        marks.push(rect(cx - s / 2.0, cy - s / 2.0, *s, *s));
    }
    marks
}

/// The letters at each height, side by side, their capitals' tops on
/// one line.
fn letters(heights: &[f64]) -> Vec<Mark> {
    let mut marks = Vec::new();
    let mut x = 0.0;
    for h in heights {
        let paths = outline(LETTERS, *h);
        let w = bounds_paths(&paths).width();
        marks.extend(
            paths
                .into_iter()
                .map(|p| Mark::Path(Affine::translate((x, 0.0)) * p)),
        );
        x += w + 3.0;
    }
    marks
}

/// The small details: slits, bars (square sheet only), islands and
/// letters, side by side.
fn details(full: bool) -> Test {
    let mut groups: Vec<(&str, Vec<Mark>)> = vec![("slits", slits())];
    if full {
        groups.push(("bars", bars()));
    }
    groups.push(("islands", islands()));
    let heights: &[f64] = if full {
        &LETTER_HEIGHTS
    } else {
        &STRIP_LETTER_HEIGHTS
    };
    groups.push(("letters", letters(heights)));
    let mut parts = Vec::new();
    let mut x = 0.0;
    for (label, marks) in groups {
        let b = bounds_of(&marks);
        let moved = marks.iter().map(|m| m.moved(x - b.x0, -b.y0)).collect();
        parts.push(part(label, moved));
        x += b.width() + 5.0;
    }
    Test { number: 3, parts }
}

/// The asymmetric F: stem on the left, a 14 mm top arm and an 11 mm
/// middle arm pointing right (+x), 20 mm tall. A mirrored or rotated
/// output shows at once.
fn f_glyph() -> Test {
    Test {
        number: 4,
        parts: vec![part(
            "f",
            vec![polygon(&[
                (0.0, 0.0),
                (14.0, 0.0),
                (14.0, 4.0),
                (4.0, 4.0),
                (4.0, 8.0),
                (11.0, 8.0),
                (11.0, 12.0),
                (4.0, 12.0),
                (4.0, 20.0),
                (0.0, 20.0),
            ])],
        )],
    }
}

/// A 100 mm ruler: the line and 11 ticks of 5 mm, every 10 mm. Each
/// stroke is its own path, so the blade lifts between them.
fn ruler(along_x: bool) -> Test {
    let mut marks = Vec::new();
    if along_x {
        marks.push(line((0.0, 5.0), (100.0, 5.0)));
        for i in 0..=10 {
            let x = 10.0 * f64::from(i);
            marks.push(line((x, 5.0), (x, 0.0)));
        }
    } else {
        marks.push(line((5.0, 0.0), (5.0, 100.0)));
        for i in 0..=10 {
            let y = 10.0 * f64::from(i);
            marks.push(line((5.0, y), (0.0, y)));
        }
    }
    let label = if along_x { "ruler-x" } else { "ruler-y" };
    Test {
        number: 5,
        parts: vec![part(label, marks)],
    }
}

/// One closed V tip with its apex at (`ax`, `ay`), pointing up (-y).
fn tip(angle: u32, ax: f64, ay: f64) -> Mark {
    let half = f64::from(angle).to_radians() / 2.0;
    let dx = TIP_LEG_MM * half.sin();
    let dy = TIP_LEG_MM * half.cos();
    polygon(&[(ax, ay), (ax + dx, ay + dy), (ax - dx, ay + dy)])
}

/// V tips in rows, `gap` mm between the bases of neighbours and between
/// the rows.
fn tips(rows: &[&[u32]], gap: f64) -> Test {
    let mut parts = Vec::new();
    let mut y = 0.0;
    for row in rows {
        let mut x = 0.0;
        let mut height: f64 = 0.0;
        for angle in *row {
            let half = f64::from(*angle).to_radians() / 2.0;
            let dx = TIP_LEG_MM * half.sin();
            height = height.max(TIP_LEG_MM * half.cos());
            parts.push(part(format!("tip-{angle}"), vec![tip(*angle, x + dx, y)]));
            x += 2.0 * dx + gap;
        }
        y += height + gap;
    }
    Test { number: 6, parts }
}

fn overcut_pair() -> Test {
    let s = OVERCUT_SQUARE_MM;
    Test {
        number: 7,
        parts: vec![
            part(NO_OVERCUT_PART, vec![rect(0.0, 0.0, s, s)]),
            part("overcut-material", vec![rect(s + 10.0, 0.0, s, s)]),
        ],
    }
}

fn circles() -> Test {
    let big = CIRCLE_RADII[CIRCLE_RADII.len() - 1];
    let mut marks = Vec::new();
    let mut x = 0.0;
    for r in CIRCLE_RADII {
        marks.push(Mark::Circle(kurbo::Point::new(x + r, big), r));
        x += 2.0 * r + 10.0;
    }
    Test {
        number: 8,
        parts: vec![part("circles", marks)],
    }
}

fn s_curve() -> Test {
    let mut p = BezPath::new();
    p.move_to((0.0, 35.0));
    p.curve_to((10.0, 0.0), (35.0, 0.0), (35.0, 20.0));
    p.curve_to((35.0, 40.0), (60.0, 40.0), (70.0, 5.0));
    Test {
        number: 9,
        parts: vec![part("s-curve", vec![Mark::Path(p)])],
    }
}

// ---------------------------------------------------------------- layout

/// A test with its number left of it, moved so the pair starts at (0, 0).
#[derive(Debug, Clone)]
struct Unit {
    parts: Vec<Part>,
    w: f64,
    h: f64,
}

fn unit(test: Test) -> Unit {
    let digits = number_marks(test.number);
    let nb = bounds_of(&digits);
    let tb = test.bounds();
    let tx = nb.width() + NUMBER_GAP_MM;
    let mut parts = vec![part(
        format!("{}-number", test.number),
        digits.iter().map(|m| m.moved(-nb.x0, -nb.y0)).collect(),
    )];
    for p in test.parts {
        parts.push(Part {
            label: format!("{}-{}", test.number, p.label),
            marks: p
                .marks
                .iter()
                .map(|m| m.moved(tx - tb.x0, -tb.y0))
                .collect(),
        });
    }
    Unit {
        parts,
        w: tx + tb.width(),
        h: nb.height().max(tb.height()),
    }
}

/// Units stacked top to bottom, `gap` apart.
fn column(units: Vec<Unit>, gap: f64) -> Unit {
    let mut parts = Vec::new();
    let (mut w, mut y): (f64, f64) = (0.0, 0.0);
    for (i, u) in units.into_iter().enumerate() {
        if i > 0 {
            y += gap;
        }
        parts.extend(u.parts.into_iter().map(|p| Part {
            label: p.label,
            marks: p.marks.iter().map(|m| m.moved(0.0, y)).collect(),
        }));
        w = w.max(u.w);
        y += u.h;
    }
    Unit { parts, w, h: y }
}

/// Lays `rows` out on a page `width` wide: each row spread evenly from
/// `margin` to `width - margin` (a lone unit stays left), rows `row_gap`
/// apart, or spread down to `height - margin` when `height` is given.
/// Returns the parts on the page and the page height.
fn lay_out(
    rows: Vec<Vec<Unit>>,
    width: f64,
    height: Option<f64>,
    margin: f64,
    row_gap: f64,
) -> (Vec<Part>, f64) {
    let total_h: f64 = rows
        .iter()
        .map(|r| r.iter().map(|u| u.h).fold(0.0, f64::max))
        .sum();
    let n_rows = rows.len();
    let row_gap = match height {
        Some(h) if n_rows > 1 => (h - 2.0 * margin - total_h) / (n_rows - 1) as f64,
        _ => row_gap,
    };
    let mut parts = Vec::new();
    let mut y = margin;
    for row in rows {
        let row_h = row.iter().map(|u| u.h).fold(0.0, f64::max);
        let used: f64 = row.iter().map(|u| u.w).sum();
        let gap = if row.len() > 1 {
            (width - 2.0 * margin - used) / (row.len() - 1) as f64
        } else {
            0.0
        };
        let mut x = margin;
        for u in row {
            parts.extend(u.parts.into_iter().map(|p| Part {
                label: p.label,
                marks: p.marks.iter().map(|m| m.moved(x, y)).collect(),
            }));
            x += u.w + gap;
        }
        y += row_h + row_gap;
    }
    let page_h = height.unwrap_or(y - row_gap + margin);
    (parts, page_h)
}

/// A laid-out test sheet.
#[derive(Debug, Clone)]
pub struct Sheet {
    pub layout: SheetLayout,
    pub width_mm: f64,
    pub height_mm: f64,
    /// The whole sheet as SVG text.
    pub svg: String,
    /// The sheet without the square that is cut without overcut, on the
    /// same page.
    pub main_svg: String,
    /// That square alone on the same page (`None` on the strip, which
    /// has no overcut pair).
    pub no_overcut_svg: Option<String>,
}

/// The width of a strip for a cutting area `area_width_mm` wide: the
/// area's width, and never less than [`STRIP_MIN_MM`].
pub fn strip_width(area_width_mm: f64) -> f64 {
    area_width_mm.max(STRIP_MIN_MM)
}

/// The sheet of `layout`. `width_mm` is the strip's width (see
/// [`strip_width`]); the square sheet is always [`SHEET_MM`].
pub fn sheet(layout: SheetLayout, width_mm: f64) -> Sheet {
    let g = STRIP_GAP_MM;
    let (parts, width, height) = match layout {
        SheetLayout::Square => {
            let rows = vec![
                vec![unit(peel()), unit(offset_closure()), unit(f_glyph())],
                vec![unit(details(true)), unit(overcut_pair())],
                vec![
                    column(
                        vec![
                            unit(tips(&[&TIP_ANGLES[..4], &TIP_ANGLES[4..]], SQUARE_GAP_MM)),
                            unit(ruler(true)),
                        ],
                        SQUARE_GAP_MM,
                    ),
                    unit(ruler(false)),
                ],
                vec![unit(circles()), unit(s_curve())],
            ];
            let (parts, h) = lay_out(rows, SHEET_MM, Some(SHEET_MM), SQUARE_GAP_MM, SQUARE_GAP_MM);
            (parts, SHEET_MM, h)
        }
        SheetLayout::Strip => {
            let width = width_mm.max(STRIP_MIN_MM);
            let rows = vec![
                vec![unit(peel()), unit(offset_closure()), unit(f_glyph())],
                vec![unit(tips(&[&STRIP_TIP_ANGLES], g)), unit(details(false))],
                vec![unit(ruler(true))],
            ];
            let (parts, h) = lay_out(rows, width, None, STRIP_MARGIN_MM, g);
            (parts, width, h)
        }
    };
    let is_zero = |p: &Part| p.label == format!("7-{NO_OVERCUT_PART}");
    let all: Vec<&Part> = parts.iter().collect();
    let main: Vec<&Part> = parts.iter().filter(|p| !is_zero(p)).collect();
    let zero: Vec<&Part> = parts.iter().filter(|p| is_zero(p)).collect();
    Sheet {
        layout,
        width_mm: width,
        height_mm: height,
        svg: svg_of(&all, width, height),
        main_svg: svg_of(&main, width, height),
        no_overcut_svg: (!zero.is_empty()).then(|| svg_of(&zero, width, height)),
    }
}

/// The whole sheet of `layout` as SVG text (see [`sheet`]).
pub fn sheet_svg(layout: SheetLayout, width_mm: f64) -> String {
    sheet(layout, width_mm).svg
}

/// A length for the SVG text: at most 4 decimals, no trailing zeros.
fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn path_data(p: &BezPath) -> String {
    let mut d = String::new();
    let pt = |q: kurbo::Point| format!("{} {}", num(q.x), num(q.y));
    for el in p.elements() {
        let _ = match el {
            PathEl::MoveTo(q) => write!(d, "M{}", pt(*q)),
            PathEl::LineTo(q) => write!(d, "L{}", pt(*q)),
            PathEl::QuadTo(a, q) => write!(d, "Q{} {}", pt(*a), pt(*q)),
            PathEl::CurveTo(a, b, q) => write!(d, "C{} {} {}", pt(*a), pt(*b), pt(*q)),
            PathEl::ClosePath => write!(d, "Z"),
        };
    }
    d
}

fn svg_of(parts: &[&Part], width: f64, height: f64) -> String {
    let (w, h) = (num(width), num(height));
    let mut s = String::new();
    let _ = writeln!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}" fill="none" stroke="#000000" stroke-width="0.1">"##
    );
    for p in parts {
        let _ = write!(s, r#"<g id="{SHEET_LABEL_PREFIX}{}">"#, p.label);
        for m in &p.marks {
            let _ = match m {
                Mark::Path(path) => write!(s, r#"<path d="{}"/>"#, path_data(path)),
                Mark::Circle(c, r) => write!(
                    s,
                    r#"<circle cx="{}" cy="{}" r="{}"/>"#,
                    num(c.x),
                    num(c.y),
                    num(*r)
                ),
            };
        }
        s.push_str("</g>\n");
    }
    s.push_str("</svg>\n");
    s
}

/// The test number of a sheet label (`flatcraft-sheet-3-slits` is 3).
pub fn test_number(label: &str) -> Option<u8> {
    let rest = label.strip_prefix(SHEET_LABEL_PREFIX)?;
    rest.split('-').next()?.parse().ok()
}

/// The numbers of the tests found in `geometry`, by the labels of its
/// paths (the way [`is_test_shape`] tells the test shape).
pub fn sheet_tests<'a>(
    geometry: impl IntoIterator<Item = &'a CutPath>,
) -> std::collections::BTreeSet<u8> {
    geometry
        .into_iter()
        .filter_map(|p| test_number(p.label.as_deref()?))
        .filter(|n| GUIDE.iter().any(|t| t.number == *n))
        .collect()
}

// ---------------------------------------------------------------- test shape

/// The test shape as SVG text: the peel test alone on a page of its own
/// size. It shows whether the knife cuts through (the squares come off),
/// cleanly (the triangle and the circle stay behind) and not too deep
/// (the backing stays whole).
pub fn test_shape_svg() -> String {
    let w = num(PEEL_WIDTH_MM);
    let h = num(PEEL_SQUARE_MM);
    let mut s = String::new();
    let _ = writeln!(
        s,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}" fill="none" stroke="#000000" stroke-width="0.1">"##
    );
    let _ = write!(s, r#"<g id="{TEST_SHAPE_LABEL}">"#);
    for m in peel_marks() {
        let _ = match m {
            Mark::Path(path) => write!(s, r#"<path d="{}"/>"#, path_data(&path)),
            Mark::Circle(c, r) => write!(
                s,
                r#"<circle cx="{}" cy="{}" r="{}"/>"#,
                num(c.x),
                num(c.y),
                num(r)
            ),
        };
    }
    s.push_str("</g>\n</svg>\n");
    s
}

/// True for the object `tools.test_shape` made: its name, and paths that
/// all carry the test shape's label.
pub fn is_test_shape(name: &str, geometry: &[CutPath]) -> bool {
    name == TEST_SHAPE_NAME
        && !geometry.is_empty()
        && geometry
            .iter()
            .all(|p| p.label.as_deref() == Some(TEST_SHAPE_LABEL))
}

// ---------------------------------------------------------------- guide

/// The setting a line of the guide changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuideSetting {
    /// The material's force.
    Force,
    /// The material's speed.
    Speed,
    /// The material's overcut.
    Overcut,
    /// The plotter's blade offset.
    BladeOffset,
    /// The plotter's scale x and scale y.
    Scale,
    /// The plotter's mirror x and mirror y.
    Mirror,
}

impl GuideSetting {
    /// Its name, as the guide's lines say it.
    pub fn name(self) -> &'static str {
        match self {
            GuideSetting::Force => "force",
            GuideSetting::Speed => "speed",
            GuideSetting::Overcut => "overcut",
            GuideSetting::BladeOffset => "blade offset",
            GuideSetting::Scale => "scale",
            GuideSetting::Mirror => "mirror",
        }
    }

    /// True for a value of the material preset, false for one of the
    /// plotter preset.
    pub fn in_material(self) -> bool {
        matches!(
            self,
            GuideSetting::Force | GuideSetting::Speed | GuideSetting::Overcut
        )
    }
}

/// One line of the guide: what you see, and what to change.
#[derive(Debug, Clone, Copy)]
pub struct GuideLine {
    pub seen: &'static str,
    /// The change, naming the setting and the direction.
    pub fix: &'static str,
    pub setting: GuideSetting,
}

/// One numbered test of the guide.
#[derive(Debug, Clone, Copy)]
pub struct GuideTest {
    pub number: u8,
    pub name: &'static str,
    /// What the test is and what to look at.
    pub look: &'static str,
    pub lines: &'static [GuideLine],
}

/// The guide's title.
pub const GUIDE_TITLE: &str = "How to read this test";
/// The guide's first lines.
pub const GUIDE_INTRO: &str = "Cut the sheet, then play detective: every test has its number cut next to it. Change one setting at a time and cut again on a fresh spot.";

const fn gl(seen: &'static str, fix: &'static str, setting: GuideSetting) -> GuideLine {
    GuideLine { seen, fix, setting }
}

/// How to read each numbered test: the one source of the Cut panel's
/// card and of the project notes.
pub const GUIDE: [GuideTest; 9] = [
    GuideTest {
        number: 1,
        name: "Peel test",
        look: "Two 20 mm squares, one with a triangle inside and one with a circle. Peel the squares off the backing: the triangle and the circle should stay behind.",
        lines: &[
            gl(
                "A square will not come off, or the triangle comes along with it",
                "the blade does not cut through, so raise the force a little",
                GuideSetting::Force,
            ),
            gl(
                "The backing is cut through too",
                "lower the force",
                GuideSetting::Force,
            ),
            gl(
                "Some spots stay uncut, or the edges are ragged",
                "lower the speed",
                GuideSetting::Speed,
            ),
        ],
    },
    GuideTest {
        number: 2,
        name: "Offset and closure",
        look: "A 30 mm square, a 25 mm circle and an 8-point star. Look at the corners, and at the spot where each cut ends.",
        lines: &[
            gl(
                "The corners are rounded",
                "raise the blade offset (how far the blade tip trails behind the holder)",
                GuideSetting::BladeOffset,
            ),
            gl(
                "The corners have little horns that stick out",
                "lower the blade offset",
                GuideSetting::BladeOffset,
            ),
            gl(
                "There is a gap where a cut ends, and the piece hangs on there",
                "raise the overcut (how far the blade cuts past the start, so the cut closes)",
                GuideSetting::Overcut,
            ),
        ],
    },
    GuideTest {
        number: 3,
        name: "Small details",
        look: "Slits and bars from 0.3 to 1.5 mm, tiny islands in a frame and letters from 4 mm up. Weed them (peel away the waste). The smallest one that survives is the limit of your blade and material.",
        lines: &[gl(
            "Tiny details tear or lift off with the waste",
            "lower the speed, or make the details of your design bigger",
            GuideSetting::Speed,
        )],
    },
    GuideTest {
        number: 4,
        name: "Mirror check",
        look: "An F that reads normally: stem on the left, arms pointing right.",
        lines: &[gl(
            "The F reads backwards or upside down, and you did not mirror the design",
            "the plotter's axes are swapped: check mirror x and mirror y of the plotter",
            GuideSetting::Mirror,
        )],
    },
    GuideTest {
        number: 5,
        name: "Ruler",
        look: "100 mm long, with a tick every 10 mm. Measure it with a real ruler.",
        lines: &[gl(
            "The ruler is shorter or longer than 100 mm",
            "change the scale of the plotter: raise it when the cut is too short, lower it when it is too long",
            GuideSetting::Scale,
        )],
    },
    GuideTest {
        number: 6,
        name: "Sharp tips",
        look: "V tips from narrow to wide. Peel them off and look at the points.",
        lines: &[
            gl(
                "The points tear or get dragged along",
                "lower the speed",
                GuideSetting::Speed,
            ),
            gl(
                "The points come out blunt",
                "raise the blade offset",
                GuideSetting::BladeOffset,
            ),
        ],
    },
    GuideTest {
        number: 7,
        name: "Overcut pair",
        look: "Two 25 mm squares: the left one (the right one when your material is cut mirrored) is cut without overcut, the other one with your material's overcut. Overcut means the blade cuts a little past the start, so the cut closes for sure.",
        lines: &[
            gl(
                "Both squares hang on at one corner",
                "raise the overcut",
                GuideSetting::Overcut,
            ),
            gl(
                "The square with overcut has a small tail past a corner",
                "lower the overcut",
                GuideSetting::Overcut,
            ),
        ],
    },
    GuideTest {
        number: 8,
        name: "Circles",
        look: "Circles from 1 to 50 mm across. The smallest round one is the smallest hole you can cut.",
        lines: &[gl(
            "Small circles come out flat or torn",
            "lower the speed",
            GuideSetting::Speed,
        )],
    },
    GuideTest {
        number: 9,
        name: "S curve",
        look: "One smooth S, to show how curves come out.",
        lines: &[gl(
            "The curve wobbles or has flat spots",
            "lower the speed",
            GuideSetting::Speed,
        )],
    },
];

/// The guide of the tests `numbers` as plain text, for the project notes.
pub fn guide_text(numbers: &[u8]) -> String {
    let mut s = format!("{GUIDE_TITLE}\n{GUIDE_INTRO}\n");
    for t in GUIDE.iter().filter(|t| numbers.contains(&t.number)) {
        let _ = write!(s, "\n{} {}: {}\n", t.number, t.name, t.look);
        for l in t.lines {
            let _ = writeln!(s, "- {}: {}.", l.seen, l.fix);
        }
    }
    s
}
