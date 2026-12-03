//! The geometry of each test, as the items the pattern packs: a test (or
//! one half of a split test) with the room for its on-screen number left
//! of it (none when the pattern holds a single test), laid out from
//! (0, 0), as it is and turned a quarter turn clockwise. The number itself
//! is never cut.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

use flatcraft_core::geometry::CutPath;
use flatcraft_core::test_pattern::{Ladder, PatternTest};
use kurbo::{Affine, BezPath, Point, Rect, Shape, Vec2};

use super::{
    CIRCLE_RADII, DETAIL_WIDTHS, ISLAND_FRAME_MM, ISLAND_SIZES, LADDER_GAP_MM, LADDER_SQUARE_MM,
    LADDER_VALUE_GAP_MM, LETTER_HEIGHTS, LETTERS, NO_OVERCUT_PART, NUMBER_GAP_MM, NUMBER_MM,
    OFFSET_CIRCLE_MM, OFFSET_SQUARE_MM, OVERCUT_SQUARE_MM, PEEL_CIRCLE_MM, PEEL_GAP_MM,
    PEEL_SQUARE_MM, PEEL_TRIANGLE_MM, STAR_INNER_MM, STAR_MM, TIP_ANGLES, TIP_GAP_MM, TIP_LEG_MM,
};

// ---------------------------------------------------------------- shapes

/// One thing to draw: a path, or a circle (drawn as `<circle>`, so its
/// size stays exact).
#[derive(Debug, Clone)]
pub(super) enum Mark {
    Path(BezPath),
    Circle(Point, f64),
}

impl Mark {
    fn bounds(&self) -> Rect {
        match self {
            Mark::Path(p) => p.bounding_box(),
            Mark::Circle(c, r) => Rect::new(c.x - r, c.y - r, c.x + r, c.y + r),
        }
    }

    pub(super) fn moved(&self, dx: f64, dy: f64) -> Mark {
        self.transformed(Affine::translate((dx, dy)))
    }

    /// The mark under `a`, a move or a turn (never a scale, so a circle
    /// keeps its radius).
    fn transformed(&self, a: Affine) -> Mark {
        match self {
            Mark::Path(p) => Mark::Path(a * p.clone()),
            Mark::Circle(c, r) => Mark::Circle(a * *c, *r),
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
pub(super) struct Part {
    pub(super) label: String,
    pub(super) marks: Vec<Mark>,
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

/// `text` as digits [`NUMBER_MM`] high, from (0, 0).
fn digits(text: &str) -> Vec<Mark> {
    outline(text, NUMBER_MM)
        .into_iter()
        .map(Mark::Path)
        .collect()
}

// ---------------------------------------------------------------- the tests

/// The peel test, from (0, 0): a square with a triangle inside, then a
/// square with a circle inside.
pub(super) fn peel_marks() -> Vec<Mark> {
    let s = PEEL_SQUARE_MM;
    let t = PEEL_TRIANGLE_MM;
    let inset = (s - t) / 2.0;
    let x2 = s + PEEL_GAP_MM;
    vec![
        rect(0.0, 0.0, s, s),
        polygon(&[(s / 2.0, inset), (s - inset, s - inset), (inset, s - inset)]),
        rect(x2, 0.0, s, s),
        Mark::Circle(Point::new(x2 + s / 2.0, s / 2.0), PEEL_CIRCLE_MM / 2.0),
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
                Mark::Circle(Point::new(circle_x, h / 2.0), c / 2.0),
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

/// One half of the small details, side by side: slits and bars
/// (`index` 0), or islands and letters (`index` 1).
fn details(index: u8) -> Test {
    let groups: Vec<(&str, Vec<Mark>)> = if index == 0 {
        vec![("slits", slits()), ("bars", bars())]
    } else {
        vec![
            ("islands", islands()),
            ("letters", letters(&LETTER_HEIGHTS)),
        ]
    };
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

/// One pair of V tips, [`TIP_GAP_MM`] between their bases: the angles
/// `2 * index` and `2 * index + 1` of [`TIP_ANGLES`], so no item is wider
/// than it must be and the pattern still fits a narrow scrap.
fn tips(index: u8) -> Test {
    let first = 2 * usize::from(index);
    let row = &TIP_ANGLES[first..first + 2];
    let mut parts = Vec::new();
    let mut x = 0.0;
    for angle in row {
        let dx = TIP_LEG_MM * (f64::from(*angle).to_radians() / 2.0).sin();
        parts.push(part(format!("tip-{angle}"), vec![tip(*angle, x + dx, 0.0)]));
        x += 2.0 * dx + TIP_GAP_MM;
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
        marks.push(Mark::Circle(Point::new(x + r, big), r));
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

/// The force ladder: a square per force in a row, each with its force
/// cut under it in small digits, centred.
fn force_ladder(ladder: &Ladder) -> Test {
    let s = LADDER_SQUARE_MM;
    let mut parts = Vec::new();
    for (i, force) in ladder.forces().into_iter().enumerate() {
        let x = i as f64 * (s + LADDER_GAP_MM);
        parts.push(part(format!("ladder-{force}"), vec![rect(x, 0.0, s, s)]));
        let value = digits(&force.to_string());
        let vb = bounds_of(&value);
        let dx = x + (s - vb.width()) / 2.0 - vb.x0;
        let dy = s + LADDER_VALUE_GAP_MM - vb.y0;
        parts.push(part(
            format!("ladder-{force}-value"),
            value.iter().map(|m| m.moved(dx, dy)).collect(),
        ));
    }
    Test { number: 10, parts }
}

// ---------------------------------------------------------------- items

/// How many items `test` is packed as.
pub(super) fn item_count(test: PatternTest) -> u8 {
    match test {
        PatternTest::Details => 2,
        PatternTest::Tips => (TIP_ANGLES.len() / 2) as u8,
        _ => 1,
    }
}

/// The test (or its half `index`) in its own coordinates, upright.
fn test_of(test: PatternTest, index: u8, ladder: &Ladder) -> Test {
    match test {
        PatternTest::Peel => peel(),
        PatternTest::Offset => offset_closure(),
        PatternTest::Details => details(index),
        PatternTest::Mirror => f_glyph(),
        PatternTest::RulerX => ruler(true),
        PatternTest::RulerY => ruler(false),
        PatternTest::Tips => tips(index),
        PatternTest::OvercutPair => overcut_pair(),
        PatternTest::Circles => circles(),
        PatternTest::SCurve => s_curve(),
        PatternTest::ForceLadder => force_ladder(ladder),
    }
}

/// `test` turned a quarter turn clockwise (on the page, y down).
fn turned(test: Test) -> Test {
    let turn = Affine::rotate(std::f64::consts::FRAC_PI_2);
    Test {
        number: test.number,
        parts: test
            .parts
            .into_iter()
            .map(|p| Part {
                label: p.label,
                marks: p.marks.iter().map(|m| m.transformed(turn)).collect(),
            })
            .collect(),
    }
}

/// A test with the room for its number left of it (or without one),
/// from (0, 0), and the size of its box. The labels are
/// `<number>-<part>`.
#[derive(Debug, Clone)]
pub(super) struct Unit {
    pub(super) parts: Vec<Part>,
    pub(super) size: Vec2,
    /// Where the test's number is shown on screen: the box the digits
    /// would take, [`NUMBER_MM`] high, at the unit's top-left. `None`
    /// when the pattern holds a single test.
    pub(super) number: Option<Rect>,
}

/// Keeps the room for the number left of the test, [`NUMBER_GAP_MM`]
/// away, its top on the test's top, and notes where the number goes. The
/// number is never cut: the window draws it (always upright). Without
/// `labelled` the test stands alone, with no room and no gap.
fn unit(test: Test, labelled: bool) -> Unit {
    let tb = test.bounds();
    let number = labelled.then(|| {
        let nb = bounds_of(&digits(&test.number.to_string()));
        Rect::new(0.0, 0.0, nb.width(), nb.height())
    });
    let (tx, number_height) =
        number.map_or((0.0, 0.0), |n| (n.width() + NUMBER_GAP_MM, n.height()));
    let parts = test
        .parts
        .into_iter()
        .map(|p| Part {
            label: format!("{}-{}", test.number, p.label),
            marks: p
                .marks
                .iter()
                .map(|m| m.moved(tx - tb.x0, -tb.y0))
                .collect(),
        })
        .collect();
    Unit {
        parts,
        size: Vec2::new(tx + tb.width(), number_height.max(tb.height())),
        number,
    }
}

/// The ladder as part of a cache key: only the force ladder's geometry
/// depends on it.
pub(super) fn ladder_key(tests: &BTreeSet<PatternTest>, ladder: &Ladder) -> Option<(u8, u8, u8)> {
    tests.contains(&PatternTest::ForceLadder).then_some((
        ladder.start_force,
        ladder.step,
        ladder.count,
    ))
}

/// An item's cache key: the test, the index, the ladder (force ladder
/// only), turned, labelled. The label room is part of it, so an item with
/// room for its number is never reused for a single test.
type UnitKey = (PatternTest, u8, Option<(u8, u8, u8)>, bool, bool);

fn unit_cache() -> &'static Mutex<BTreeMap<UnitKey, Arc<Unit>>> {
    static CACHE: OnceLock<Mutex<BTreeMap<UnitKey, Arc<Unit>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn paths_cache() -> &'static Mutex<BTreeMap<UnitKey, Arc<Vec<CutPath>>>> {
    static CACHE: OnceLock<Mutex<BTreeMap<UnitKey, Arc<Vec<CutPath>>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

pub(super) fn clear_item_caches() {
    unit_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    paths_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
}

fn unit_key(test: PatternTest, index: u8, ladder: &Ladder, turn: bool, labelled: bool) -> UnitKey {
    let ladder = (test == PatternTest::ForceLadder).then_some((
        ladder.start_force,
        ladder.step,
        ladder.count,
    ));
    (test, index, ladder, turn, labelled)
}

/// The item `index` of `test`, with the room for its number when
/// `labelled`, as it is or turned (cached). An index the test does not
/// have gives an empty unit.
pub(super) fn item_unit(
    test: PatternTest,
    index: u8,
    ladder: &Ladder,
    turn: bool,
    labelled: bool,
) -> Arc<Unit> {
    let key = unit_key(test, index, ladder, turn, labelled);
    if let Some(found) = unit_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        return found.clone();
    }
    let made = Arc::new(if index < item_count(test) {
        let t = test_of(test, index, ladder);
        unit(if turn { turned(t) } else { t }, labelled)
    } else {
        Unit {
            parts: Vec::new(),
            size: Vec2::ZERO,
            number: None,
        }
    });
    unit_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_insert(made)
        .clone()
}

/// One box the pattern packs: a test, or one half of a split test (the
/// tips and the details), with the room for its on-screen number when the
/// pattern has more than one test ([`super::labelled`]). `size` is its
/// box as it is, `turned_size` its box turned a quarter turn clockwise
/// with the number's room still upright, when the test may turn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    pub test: PatternTest,
    /// 0, or 1 for the second half of a split test.
    pub index: u8,
    pub size: Vec2,
    pub turned_size: Option<Vec2>,
}

/// The items of `tests`, in [`PatternTest`] order, then by index, with
/// the room for their numbers when there is more than one test.
pub fn items(tests: &BTreeSet<PatternTest>, ladder: &Ladder) -> Vec<Item> {
    let labelled = super::labelled(tests);
    tests
        .iter()
        .flat_map(|&test| {
            (0..item_count(test)).map(move |index| Item {
                test,
                index,
                size: item_unit(test, index, ladder, false, labelled).size,
                turned_size: test
                    .may_turn()
                    .then(|| item_unit(test, index, ladder, true, labelled).size),
            })
        })
        .collect()
}

/// The paths of one item, as it is or `turned`, with the room for its
/// number when `labelled` (pass [`super::labelled`] of the pattern's
/// tests), from (0, 0), labelled as on the pattern
/// (`flatcraft-sheet-<number>-<part>`). The number is not among them.
/// They are the pattern's own paths: made from the same SVG text, so what
/// the window draws for an item is what is cut. Cached.
pub fn item_paths(
    test: PatternTest,
    index: u8,
    ladder: &Ladder,
    turned: bool,
    labelled: bool,
) -> Arc<Vec<CutPath>> {
    let key = unit_key(test, index, ladder, turned, labelled);
    if let Some(found) = paths_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        return found.clone();
    }
    let u = item_unit(test, index, ladder, turned, labelled);
    let svg = super::layout::svg_of(u.parts.iter(), u.size.x, u.size.y);
    let paths = Arc::new(super::layout::import(&svg));
    paths_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_insert(paths)
        .clone()
}
