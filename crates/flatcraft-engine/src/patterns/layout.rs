//! Packing the items, the width table (the frontier) and the SVG.
//!
//! Given a width, the pattern packs its items with the Auto arrange
//! packer ([`crate::placement::pack`]) for the least height. Given a
//! height, it needs the narrowest width that is that low; the packer is
//! greedy, so the height does not surely fall as the width grows. So the
//! pattern packs once per test set and ladder at every width from the
//! narrowest to all items in one row, [`TABLE_STEP_MM`] apart, and keeps
//! a width only when it is lower than every narrower one. Lookups are a
//! binary search over that table, and between two entries the layout
//! does not change.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::sync::{Arc, Mutex, OnceLock};

use flatcraft_core::geometry::CutPath;
use flatcraft_core::test_pattern::{Ladder, PatternSize, PatternTest, TestPattern};
use kurbo::{BezPath, PathEl, Point, Rect, Vec2};

use super::items::{Mark, Part, clear_item_caches, item_unit, items, ladder_key};
use super::{GAP_MM, MARGIN_MM, OPEN_HEIGHT_MM, SHEET_LABEL_PREFIX, TABLE_STEP_MM};
use crate::placement::{PackItem, pack};

/// Where one item lies on the page, in page mm: the top-left of its box
/// (of its turned box when `turned`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ItemPlace {
    pub test: PatternTest,
    pub index: u8,
    pub origin: Point,
    pub turned: bool,
}

/// A packed pattern: its page (from (0, 0)) and where each item lies,
/// in [`PatternTest`] order, then by index.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub page: Vec2,
    pub places: Vec<ItemPlace>,
}

/// Width and height within this, mm, count as the same in a lookup.
const LOOKUP_EPS: f64 = 1e-9;
/// A packed height must be lower by more than this, mm, to enter the
/// table (the packer's grid is 1e-6 mm).
const LOWER_EPS: f64 = 1e-6;

/// The width table of one test set and ladder: `(width, height, places)`
/// with the width strictly growing and the height strictly falling. Each
/// entry is the layout packed at the narrowest width that reached its
/// height.
#[derive(Debug, Clone, PartialEq)]
pub struct Frontier {
    entries: Vec<(f64, f64, Vec<ItemPlace>)>,
}

impl Frontier {
    /// The narrowest page: the widest item's narrower shape plus the
    /// margins.
    pub fn min_width(&self) -> f64 {
        self.entries[0].0
    }

    /// The lowest page: all items in one row, or lower if the packer
    /// found it.
    pub fn min_height(&self) -> f64 {
        self.entries[self.entries.len() - 1].1
    }

    /// The layout for a page `w` mm wide: the last entry not wider, on a
    /// page `w` wide and as high as that entry. Below the smallest width,
    /// the smallest layout on its own page.
    pub fn for_width(&self, w: f64) -> Layout {
        let n = self.entries.partition_point(|e| e.0 <= w + LOOKUP_EPS);
        match n.checked_sub(1) {
            Some(k) => {
                let (_, h, places) = &self.entries[k];
                Layout {
                    page: Vec2::new(w, *h),
                    places: places.clone(),
                }
            }
            None => self.layout_of(0),
        }
    }

    /// The layout for a page `h` mm high: the first entry not higher, on
    /// a page as wide as that entry (the narrowest that fits) and `h`
    /// high. Below the smallest height, the lowest layout on its own page.
    pub fn for_height(&self, h: f64) -> Layout {
        let k = self.entries.partition_point(|e| e.1 > h + LOOKUP_EPS);
        if k == self.entries.len() {
            return self.layout_of(k - 1);
        }
        let (w, _, places) = &self.entries[k];
        Layout {
            page: Vec2::new(*w, h),
            places: places.clone(),
        }
    }

    fn layout_of(&self, k: usize) -> Layout {
        let (w, h, places) = &self.entries[k];
        Layout {
            page: Vec2::new(*w, *h),
            places: places.clone(),
        }
    }

    /// The table itself, for tests.
    #[doc(hidden)]
    pub fn entries(&self) -> &[(f64, f64, Vec<ItemPlace>)] {
        &self.entries
    }
}

/// Packs the items of `tests` at every table width and keeps the
/// frontier, without the cache: [`frontier`] is the one to call. Public
/// for tests that must build afresh without clearing the shared cache.
#[doc(hidden)]
pub fn build_frontier(tests: &BTreeSet<PatternTest>, ladder: &Ladder) -> Frontier {
    let list = items(tests, ladder);
    if list.is_empty() {
        let side = 2.0 * MARGIN_MM;
        return Frontier {
            entries: vec![(side, side, Vec::new())],
        };
    }
    let packed: Vec<PackItem<(PatternTest, u8)>> = list
        .iter()
        .map(|i| PackItem {
            key: (i.test, i.index),
            bounds: Rect::new(0.0, 0.0, i.size.x, i.size.y),
            turned: i.turned_size,
        })
        .collect();
    let narrowest = list
        .iter()
        .map(|i| i.turned_size.map_or(i.size.x, |t| t.x.min(i.size.x)))
        .fold(0.0, f64::max);
    let w_min = narrowest + 2.0 * MARGIN_MM;
    let row: f64 = list.iter().map(|i| i.size.x).sum();
    let w_max = (row + GAP_MM * (list.len() - 1) as f64 + 2.0 * MARGIN_MM).max(w_min);
    let steps = ((w_max - w_min) / TABLE_STEP_MM).floor() as usize;
    let mut widths: Vec<f64> = (0..=steps)
        .map(|k| w_min + k as f64 * TABLE_STEP_MM)
        .collect();
    if widths.last().is_some_and(|w| w_max - w > LOOKUP_EPS) {
        widths.push(w_max);
    }
    let pack_at = |w: f64| {
        let area = Rect::new(MARGIN_MM, MARGIN_MM, w - MARGIN_MM, OPEN_HEIGHT_MM);
        let packing = pack(&packed, &[], area, GAP_MM);
        let mut places: Vec<ItemPlace> = packing
            .placed
            .iter()
            .map(|p| ItemPlace {
                test: p.key.0,
                index: p.key.1,
                origin: p.delta.to_point(),
                turned: p.turned,
            })
            .collect();
        places.sort_by_key(|p| (p.test, p.index));
        (
            packing.did_not_fit.is_empty(),
            packing.bottom + MARGIN_MM,
            places,
        )
    };
    let mut entries: Vec<(f64, f64, Vec<ItemPlace>)> = Vec::new();
    for w in widths {
        let (all_fit, h, places) = pack_at(w);
        debug_assert!(all_fit, "{w}: every item fits");
        if !all_fit || entries.last().is_some_and(|e| h >= e.1 - LOWER_EPS) {
            continue;
        }
        entries.push((w, h, places));
    }
    if entries.is_empty() {
        // Never happens (every item fits from `w_min` on), but a table
        // is never empty: the one row at `w_max` is always there.
        let (_, h, places) = pack_at(w_max);
        entries.push((w_max, h, places));
    }
    Frontier { entries }
}

type FrontierKey = (Vec<PatternTest>, Option<(u8, u8, u8)>);

fn frontier_cache() -> &'static Mutex<BTreeMap<FrontierKey, Arc<Frontier>>> {
    static CACHE: OnceLock<Mutex<BTreeMap<FrontierKey, Arc<Frontier>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The width table of `tests` with `ladder`, cached for the process (the
/// ladder counts only when the force ladder is on). The cache, like the
/// item caches, holds one entry per distinct test set and ladder used, so
/// it stays small.
pub fn frontier(tests: &BTreeSet<PatternTest>, ladder: &Ladder) -> Arc<Frontier> {
    let key: FrontierKey = (tests.iter().copied().collect(), ladder_key(tests, ladder));
    if let Some(found) = frontier_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&key)
    {
        return found.clone();
    }
    // Built outside the lock, so a lookup of another table never waits.
    let made = Arc::new(build_frontier(tests, ladder));
    frontier_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(key)
        .or_insert(made)
        .clone()
}

/// Forgets every cached table and item, so the next call builds afresh.
#[doc(hidden)]
pub fn clear_cache() {
    frontier_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clear();
    clear_item_caches();
}

/// The layout of `p`: by the width or the height that was set.
pub fn layout(p: &TestPattern) -> Layout {
    let f = frontier(&p.tests, &p.ladder);
    match p.size {
        PatternSize::Width(w) => f.for_width(w),
        PatternSize::Height(h) => f.for_height(h),
    }
}

/// The pattern `p` as SVG text, with its layout: the page `0 0 w h` in
/// mm, one `<g id>` per part, paths and circles only (no text, so no
/// font is needed).
pub fn pattern_svg(p: &TestPattern) -> (String, Layout) {
    let l = layout(p);
    let labelled = super::labelled(&p.tests);
    let mut parts: Vec<Part> = Vec::new();
    for place in &l.places {
        let unit = item_unit(place.test, place.index, &p.ladder, place.turned, labelled);
        parts.extend(unit.parts.iter().map(|part| {
            Part {
                label: part.label.clone(),
                marks: part
                    .marks
                    .iter()
                    .map(|m| m.moved(place.origin.x, place.origin.y))
                    .collect(),
            }
        }));
    }
    (svg_of(parts.iter(), l.page.x, l.page.y), l)
}

/// Where each test's number is shown on screen, for the pattern `p`
/// packed as `layout` (its own [`layout`], or a live one while it is
/// sized): one `(test number, box)` per placed item, in page mm (the
/// object's own coordinates), the box the digits would take,
/// [`super::NUMBER_MM`] high, left of the item's test and upright also
/// when the item is turned. Empty for a pattern with a single test. The
/// numbers are never cut: they are not among the pattern's paths.
pub fn number_labels(p: &TestPattern, layout: &Layout) -> Vec<(u8, Rect)> {
    let labelled = super::labelled(&p.tests);
    layout
        .places
        .iter()
        .filter_map(|place| {
            let unit = item_unit(place.test, place.index, &p.ladder, place.turned, labelled);
            let b = unit.number?;
            Some((place.test.number(), b + place.origin.to_vec2()))
        })
        .collect()
}

// ---------------------------------------------------------------- SVG text

/// A length for the SVG text: at most 4 decimals, no trailing zeros.
pub(super) fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn path_data(p: &BezPath) -> String {
    let mut d = String::new();
    let pt = |q: Point| format!("{} {}", num(q.x), num(q.y));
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

/// The opening `<svg>` tag of a page `width` x `height` mm.
pub(super) fn svg_open(width: f64, height: f64) -> String {
    let (w, h) = (num(width), num(height));
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}" fill="none" stroke="#000000" stroke-width="0.1">"##
    )
}

/// `m` as one SVG element.
pub(super) fn write_mark(s: &mut String, m: &Mark) {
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

/// `parts` on a page `width` x `height` mm, one `<g id>` per part on a
/// line of its own.
pub(super) fn svg_of<'a>(parts: impl Iterator<Item = &'a Part>, width: f64, height: f64) -> String {
    let mut s = svg_open(width, height);
    s.push('\n');
    for p in parts {
        let _ = write!(s, r#"<g id="{SHEET_LABEL_PREFIX}{}">"#, p.label);
        for m in &p.marks {
            write_mark(&mut s, m);
        }
        s.push_str("</g>\n");
    }
    s.push_str("</svg>\n");
    s
}

/// The paths of SVG text the pattern wrote: it needs no font.
pub(super) fn import(svg: &str) -> Vec<CutPath> {
    static NO_FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    let fonts = NO_FONTS.get_or_init(|| Arc::new(usvg::fontdb::Database::new()));
    flatcraft_import::svg::import_svg(svg.as_bytes(), fonts.clone())
        .map(|i| i.paths)
        .unwrap_or_default()
}
