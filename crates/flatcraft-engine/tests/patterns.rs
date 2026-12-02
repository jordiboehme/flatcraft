//! The test pattern: its tests as items, the width table, the SVG, the
//! guide, and preview rendering.

use std::collections::BTreeSet;
use std::time::Instant;

use flatcraft_core::geometry::{CutPath, bounds};
use flatcraft_core::test_pattern::{Ladder, PatternSize, PatternTest, Preset, TestPattern};
use flatcraft_device::ProfileStore;
use flatcraft_device::gpgl::quantize::to_device;
use flatcraft_engine::commands::tools::SheetLayout;
use flatcraft_engine::job;
use flatcraft_engine::patterns::{
    self, GAP_MM, Item, Layout, MARGIN_MM, NUMBER_MM, TIP_ANGLES, frontier, item_paths, items,
    layout, pattern_svg,
};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::preview::{PreviewKind, render_png};
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_import::svg::import_svg;
use kurbo::{PathEl, Point, Rect, Shape, Vec2};
use serde_json::{Value, json};

fn session(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    let prefs = Preferences {
        output_dir: Some(dir.path().join("output")),
        ..Preferences::default()
    };
    Session::new(profiles, prefs, false, dir.path().to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

const P: &str = "flatcraft-sheet-";

fn labelled<'a>(paths: &'a [CutPath], label: &str) -> Vec<&'a CutPath> {
    let full = format!("{P}{label}");
    paths
        .iter()
        .filter(|p| p.label.as_deref() == Some(full.as_str()))
        .collect()
}

fn bounds_of(paths: &[&CutPath]) -> Rect {
    let owned: Vec<CutPath> = paths.iter().map(|p| (*p).clone()).collect();
    bounds(&owned).expect("paths have bounds")
}

fn gap(a: &Rect, b: &Rect) -> f64 {
    let dx = (a.x0 - b.x1).max(b.x0 - a.x1);
    let dy = (a.y0 - b.y1).max(b.y0 - a.y1);
    dx.max(dy)
}

/// The labels of `paths` without the common prefix.
fn labels(paths: &[CutPath]) -> BTreeSet<String> {
    paths
        .iter()
        .map(|p| {
            p.label
                .as_deref()
                .unwrap()
                .strip_prefix(P)
                .unwrap()
                .to_string()
        })
        .collect()
}

const LADDER: Ladder = Ladder {
    start_force: 12,
    step: 2,
    count: 5,
};

fn quick() -> BTreeSet<PatternTest> {
    Preset::QuickCheck.tests(false)
}

/// Every test, the force ladder included.
fn everything() -> BTreeSet<PatternTest> {
    Preset::Everything.tests(true)
}

/// Three seeded random sets of at least two tests (xorshift, so the sets
/// are the same on every run).
fn random_sets() -> Vec<BTreeSet<PatternTest>> {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    (0..3)
        .map(|_| {
            loop {
                let bits = next();
                let set: BTreeSet<PatternTest> = PatternTest::ALL
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| (bits >> i) & 1 == 1)
                    .map(|(_, t)| *t)
                    .collect();
                if set.len() >= 2 {
                    break set;
                }
            }
        })
        .collect()
}

/// The number of items of a test.
fn parts_of(t: PatternTest) -> u8 {
    match t {
        PatternTest::Tips => 4,
        PatternTest::Details => 2,
        _ => 1,
    }
}

/// The item of `(test, index)` in `list`.
fn item_of(list: &[Item], test: PatternTest, index: u8) -> Item {
    *list
        .iter()
        .find(|i| i.test == test && i.index == index)
        .unwrap_or_else(|| panic!("no item {test:?} {index}"))
}

/// The box each place of `l` takes on the page.
fn boxes(list: &[Item], l: &Layout) -> Vec<(PatternTest, u8, Rect)> {
    l.places
        .iter()
        .map(|p| {
            let item = item_of(list, p.test, p.index);
            let size = if p.turned {
                item.turned_size.expect("turned only when it may turn")
            } else {
                item.size
            };
            (
                p.test,
                p.index,
                Rect::from_origin_size(p.origin, size.to_size()),
            )
        })
        .collect()
}

/// For each set: every layout from the smallest width to 300 mm more in
/// 7 mm steps, and the layout of each frontier entry's height.
fn all_layouts() -> Vec<(BTreeSet<PatternTest>, Layout)> {
    let mut sets = vec![quick(), everything()];
    sets.extend(random_sets());
    let mut out = Vec::new();
    for set in sets {
        let f = frontier(&set, &LADDER);
        let mut w = f.min_width();
        while w <= f.min_width() + 300.0 {
            out.push((set.clone(), f.for_width(w)));
            w += 7.0;
        }
        for (_, h, _) in f.entries() {
            out.push((set.clone(), f.for_height(*h)));
        }
    }
    out
}

// ---------------------------------------------------------------- items

#[test]
fn every_test_keeps_its_number_and_labels() {
    for t in PatternTest::ALL {
        for index in 0..parts_of(t) {
            for turned in [false, true] {
                if turned && !t.may_turn() {
                    continue;
                }
                let paths = item_paths(t, index, &LADDER, turned);
                assert!(!paths.is_empty(), "{t:?} {index}");
                for p in paths.iter() {
                    let l = p.label.as_deref().unwrap();
                    assert_eq!(patterns::test_number(l), Some(t.number()), "{l}");
                }
                let ls = labels(&paths);
                assert!(ls.contains(&format!("{}-number", t.number())), "{ls:?}");
            }
        }
    }
    let ls = |t, i| labels(&item_paths(t, i, &LADDER, false));
    // The tips are four items of two, in angle order.
    for (index, pair) in [[15, 30], [45, 60], [90, 120], [150, 170]]
        .into_iter()
        .enumerate()
    {
        let tips = ls(PatternTest::Tips, index as u8);
        let want: BTreeSet<String> = std::iter::once("6-number".to_string())
            .chain(pair.iter().map(|a| format!("6-tip-{a}")))
            .collect();
        assert_eq!(tips, want, "tips item {index}");
    }
    let want = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    assert_eq!(
        ls(PatternTest::Details, 0),
        want(&["3-number", "3-slits", "3-bars"])
    );
    assert_eq!(
        ls(PatternTest::Details, 1),
        want(&["3-number", "3-islands", "3-letters"])
    );
    let pair = ls(PatternTest::OvercutPair, 0);
    assert!(pair.contains("7-overcut-0") && pair.contains("7-overcut-material"));
    assert_eq!(
        patterns::NO_OVERCUT_LABEL,
        format!("{P}7-{}", patterns::NO_OVERCUT_PART)
    );
    // Fifteen items at most: four for the tips, two for the details.
    let all: BTreeSet<PatternTest> = PatternTest::ALL.into();
    let list = items(&all, &LADDER);
    assert_eq!(list.len(), 15);
    let order: Vec<(PatternTest, u8)> = list.iter().map(|i| (i.test, i.index)).collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted, "items come in PatternTest order, then index");
    for i in &list {
        assert_eq!(i.turned_size.is_some(), i.test.may_turn(), "{:?}", i.test);
    }
}

#[test]
fn item_paths_fill_their_item_box() {
    // The packed box is the real geometry: what the window draws and what
    // is cut lies exactly in it.
    let all: BTreeSet<PatternTest> = PatternTest::ALL.into();
    for item in items(&all, &LADDER) {
        for (turned, size) in [(false, Some(item.size)), (true, item.turned_size)] {
            let Some(size) = size else { continue };
            let b = bounds(&item_paths(item.test, item.index, &LADDER, turned)).unwrap();
            assert!(
                b.x0.abs() < 1e-3
                    && b.y0.abs() < 1e-3
                    && (b.width() - size.x).abs() < 1e-3
                    && (b.height() - size.y).abs() < 1e-3,
                "{:?} {} turned {turned}: {b:?} vs {size:?}",
                item.test,
                item.index
            );
        }
    }
}

#[test]
fn numbers_stay_upright_when_a_test_turns() {
    let plain = item_paths(PatternTest::Peel, 0, &LADDER, false);
    let turned = item_paths(PatternTest::Peel, 0, &LADDER, true);
    let size = |paths: &[CutPath], l: &str| {
        let b = bounds_of(&labelled(paths, l));
        Vec2::new(b.width(), b.height())
    };
    // (The importer works in f32: 1e-4 mm is far below a blade's width.)
    let (a, b) = (size(&plain, "1-number"), size(&turned, "1-number"));
    assert!((a - b).hypot() < 1e-4, "{a:?} {b:?}");
    let (a, b) = (size(&plain, "1-peel"), size(&turned, "1-peel"));
    assert!(
        (a.x - b.y).abs() < 1e-4 && (a.y - b.x).abs() < 1e-4,
        "{a:?} {b:?}"
    );
    // The number stays left of the test, at its top.
    let nb = bounds_of(&labelled(&turned, "1-number"));
    let tb = bounds_of(&labelled(&turned, "1-peel"));
    assert!(
        nb.x1 < tb.x0 && (nb.y0 - tb.y0).abs() < 1e-4,
        "{nb:?} {tb:?}"
    );
    // A quarter turn clockwise: the first square (the one with the
    // triangle) ends up on top, the one with the circle below it.
    let inner = |size: f64| {
        labelled(&turned, "1-peel")
            .into_iter()
            .map(|p| p.path.bounding_box())
            .find(|r| (r.width() - size).abs() < 1e-3)
            .unwrap()
    };
    let (triangle, circle) = (inner(10.0), inner(12.0));
    assert!(triangle.center().y < circle.center().y);
    assert!((triangle.center().x - circle.center().x).abs() < 1e-3);
}

#[test]
fn ladder_squares_carry_their_force() {
    let paths = item_paths(PatternTest::ForceLadder, 0, &LADDER, false);
    let ls = labels(&paths);
    for force in [12, 14, 16, 18, 20] {
        assert!(ls.contains(&format!("10-ladder-{force}")), "{ls:?}");
        assert!(ls.contains(&format!("10-ladder-{force}-value")), "{ls:?}");
        let sq = bounds_of(&labelled(&paths, &format!("10-ladder-{force}")));
        assert!((sq.width() - 10.0).abs() < 1e-3 && (sq.height() - 10.0).abs() < 1e-3);
        // The value is cut under its square, about 4 mm high, 2 mm below.
        let v = bounds_of(&labelled(&paths, &format!("10-ladder-{force}-value")));
        assert!((v.y0 - sq.y1 - 2.0).abs() < 1e-3, "{v:?} {sq:?}");
        assert!((v.height() - NUMBER_MM).abs() < 0.3, "{v:?}");
        assert!(v.x0 >= sq.x0 && v.x1 <= sq.x1, "{v:?} {sq:?}");
    }
    assert!(!ls.contains("10-ladder-22"));
    assert!(ls.contains("10-ladder-12-value"));
    // The squares are 5 mm apart in one row.
    let a = bounds_of(&labelled(&paths, "10-ladder-12"));
    let b = bounds_of(&labelled(&paths, "10-ladder-14"));
    assert!((b.x0 - a.x1 - 5.0).abs() < 1e-3 && (a.y0 - b.y0).abs() < 1e-6);
}

#[test]
fn tests_keep_their_true_size() {
    let one = |t| item_paths(t, 0, &LADDER, false);
    let rx = bounds_of(&labelled(&one(PatternTest::RulerX), "5-ruler-x"));
    assert!((rx.width() - 100.0).abs() < 1e-3, "{rx:?}");
    let ry = bounds_of(&labelled(&one(PatternTest::RulerY), "5-ruler-y"));
    assert!((ry.height() - 100.0).abs() < 1e-3, "{ry:?}");
    let f = bounds_of(&labelled(&one(PatternTest::Mirror), "4-f"));
    assert!((f.height() - 20.0).abs() < 1e-3, "{f:?}");
    let pair = one(PatternTest::OvercutPair);
    let mut overcut = labelled(&pair, "7-overcut-0");
    overcut.extend(labelled(&pair, "7-overcut-material"));
    assert_eq!(overcut.len(), 2);
    for sq in overcut {
        let b = sq.path.bounding_box();
        assert!((b.width() - 25.0).abs() < 1e-3 && (b.height() - 25.0).abs() < 1e-3);
    }
    let offset = one(PatternTest::Offset);
    let mut widths: Vec<f64> = labelled(&offset, "2-offset")
        .iter()
        .map(|p| p.path.bounding_box().width())
        .collect();
    widths.sort_by(f64::total_cmp);
    assert_eq!(widths.len(), 3);
    for (w, want) in widths.iter().zip([25.0, 30.0, 40.0]) {
        assert!((w - want).abs() < 1e-3, "{widths:?}");
    }
    let circles = one(PatternTest::Circles);
    let mut diameters: Vec<f64> = labelled(&circles, "8-circles")
        .iter()
        .map(|p| p.path.bounding_box().width())
        .collect();
    diameters.sort_by(f64::total_cmp);
    let want = [1.0, 2.0, 4.0, 10.0, 20.0, 50.0];
    assert_eq!(diameters.len(), want.len());
    for (d, w) in diameters.iter().zip(want) {
        assert!((d - w).abs() < 1e-3, "{d} vs {w}");
    }
}

#[test]
fn every_item_has_its_number_left_of_it() {
    let all: BTreeSet<PatternTest> = PatternTest::ALL.into();
    for item in items(&all, &LADDER) {
        let paths = item_paths(item.test, item.index, &LADDER, false);
        let n = item.test.number();
        let number = labelled(&paths, &format!("{n}-number"));
        assert!(!number.is_empty(), "{:?}: no number", item.test);
        // Small digits, about 4 mm high.
        let nb = bounds_of(&number);
        assert!(
            (nb.height() - NUMBER_MM).abs() < 0.3,
            "{:?}: {nb:?}",
            item.test
        );
        // Left of its test, 2 mm away, at its top.
        let test: Vec<&CutPath> = paths
            .iter()
            .filter(|p| !p.label.as_deref().unwrap().ends_with("-number"))
            .collect();
        let tb = bounds_of(&test);
        assert!(
            nb.x1 <= tb.x0 && (tb.x0 - nb.x1 - 2.0).abs() < 1e-3 && (nb.y0 - tb.y0).abs() < 1e-3,
            "{:?}: number {nb:?}, test {tb:?}",
            item.test
        );
    }
    // The digits are the right ones: "1" is one ring, "6" has a hole.
    let rings = |t: PatternTest| {
        let paths = item_paths(t, 0, &LADDER, false);
        labelled(&paths, &format!("{}-number", t.number()))
            .iter()
            .flat_map(|p| p.path.elements().iter())
            .filter(|e| matches!(e, PathEl::MoveTo(_)))
            .count()
    };
    assert_eq!(rings(PatternTest::Peel), 1);
    assert_eq!(rings(PatternTest::Tips), 2);
}

#[test]
fn rulers_are_twelve_separate_paths_with_10_mm_ticks() {
    for (test, label, along_x) in [
        (PatternTest::RulerX, "5-ruler-x", true),
        (PatternTest::RulerY, "5-ruler-y", false),
    ] {
        let paths = item_paths(test, 0, &LADDER, false);
        let rs = labelled(&paths, label);
        assert_eq!(rs.len(), 12, "{label}: 1 line + 11 ticks");
        for r in &rs {
            let subpaths = r
                .path
                .elements()
                .iter()
                .filter(|e| matches!(e, PathEl::MoveTo(_)))
                .count();
            assert_eq!(subpaths, 1, "{label}: one stroke per path");
        }
        let rects: Vec<Rect> = rs.iter().map(|r| r.path.bounding_box()).collect();
        let long = |r: &Rect| if along_x { r.width() } else { r.height() };
        let (lines, ticks): (Vec<_>, Vec<_>) = rects.iter().partition(|r| long(r) > 50.0);
        assert_eq!(lines.len(), 1);
        assert!((long(lines[0]) - 100.0).abs() < 1e-3);
        assert_eq!(ticks.len(), 11);
        let mut pos: Vec<f64> = ticks
            .iter()
            .map(|r| if along_x { r.x0 } else { r.y0 })
            .collect();
        pos.sort_by(f64::total_cmp);
        for w in pos.windows(2) {
            assert!((w[1] - w[0] - 10.0).abs() < 1e-3, "{label}: tick spacing");
        }
        for t in &ticks {
            assert!((if along_x { t.height() } else { t.width() } - 5.0).abs() < 1e-3);
        }
    }
}

/// Angle at the apex (the point with the smallest y) of a closed triangle, deg.
fn apex_angle(p: &CutPath) -> f64 {
    let pts: Vec<Point> = p
        .path
        .elements()
        .iter()
        .filter_map(|e| match e {
            PathEl::MoveTo(q) | PathEl::LineTo(q) => Some(*q),
            _ => None,
        })
        .collect();
    assert!(
        p.path
            .elements()
            .iter()
            .any(|e| matches!(e, PathEl::ClosePath)),
        "a tip must be closed"
    );
    let mut distinct: Vec<Point> = Vec::new();
    for q in pts {
        if !distinct.iter().any(|d| d.distance(q) < 1e-6) {
            distinct.push(q);
        }
    }
    assert_eq!(distinct.len(), 3, "a tip is a triangle");
    let apex = *distinct.iter().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
    let others: Vec<Point> = distinct.into_iter().filter(|q| *q != apex).collect();
    let (a, b) = (others[0] - apex, others[1] - apex);
    assert!((a.hypot() - 20.0).abs() < 1e-3 && (b.hypot() - 20.0).abs() < 1e-3);
    (a.dot(b) / (a.hypot() * b.hypot())).acos().to_degrees()
}

#[test]
fn the_tips_hold_eight_angles_pointing_up() {
    let paths: Vec<CutPath> = (0..4)
        .flat_map(|i| item_paths(PatternTest::Tips, i, &LADDER, false).to_vec())
        .collect();
    let tips: Vec<&CutPath> = paths
        .iter()
        .filter(|p| {
            p.label
                .as_deref()
                .is_some_and(|l| l.starts_with("flatcraft-sheet-6-tip-"))
        })
        .collect();
    assert_eq!(tips.len(), 8);
    for want in TIP_ANGLES {
        let label = format!("6-tip-{want}");
        let tip = labelled(&paths, &label);
        assert_eq!(tip.len(), 1, "{label}");
        let got = apex_angle(tip[0]);
        assert!((got - f64::from(want)).abs() < 0.01, "{label}: {got}");
    }
}

// ---------------------------------------------------------------- guide

#[test]
fn the_guide_has_ten_tests() {
    assert_eq!(patterns::GUIDE.len(), 10);
    let ladder = &patterns::GUIDE[9];
    assert_eq!(ladder.number, 10);
    assert_eq!(ladder.name, "Force ladder");
    assert!(!ladder.lines.is_empty());
    for l in ladder.lines {
        assert_eq!(l.setting, patterns::GuideSetting::Force);
    }
    assert!(patterns::GUIDE_INTRO.contains("Cut the pattern"));
    for t in &patterns::GUIDE {
        assert!(!t.look.contains('\u{2014}') && !t.name.contains('\u{2014}'));
        for l in t.lines {
            assert!(!l.seen.contains('\u{2014}') && !l.fix.contains('\u{2014}'));
        }
    }
    assert!(!patterns::GUIDE_INTRO.contains('\u{2014}'));
    assert_eq!(patterns::guide_tests(&quick()), vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(
        patterns::guide_tests(&everything()),
        (1..=10).collect::<Vec<u8>>()
    );
    let rulers: BTreeSet<PatternTest> = [PatternTest::RulerX, PatternTest::RulerY].into();
    assert_eq!(patterns::guide_tests(&rulers), vec![5]);
}

// ---------------------------------------------------------------- packing

#[test]
fn layouts_never_overlap_and_keep_the_gap() {
    for (set, l) in all_layouts() {
        let list = items(&set, &LADDER);
        assert_eq!(l.places.len(), list.len(), "{set:?}: every item is placed");
        let b = boxes(&list, &l);
        for (t, i, r) in &b {
            assert!(
                r.x0 >= MARGIN_MM - 1e-6
                    && r.y0 >= MARGIN_MM - 1e-6
                    && r.x1 <= l.page.x - MARGIN_MM + 1e-6
                    && r.y1 <= l.page.y - MARGIN_MM + 1e-6,
                "{set:?}: {t:?} {i} at {r:?} on a page {:?}",
                l.page
            );
        }
        for (k, (ta, ia, a)) in b.iter().enumerate() {
            for (tb, ib, bb) in &b[k + 1..] {
                assert!(
                    gap(a, bb) >= GAP_MM - 1e-6,
                    "{set:?}: {ta:?} {ia} and {tb:?} {ib} are {} apart",
                    gap(a, bb)
                );
            }
        }
    }
}

#[test]
fn turning_tests_only_turn_when_allowed() {
    let mut turned = 0;
    for (set, l) in all_layouts() {
        for p in &l.places {
            if p.turned {
                turned += 1;
                assert!(p.test.may_turn(), "{set:?}: {:?} turned", p.test);
            }
        }
    }
    eprintln!("turned items over all layouts: {turned}");
}

#[test]
fn the_frontier_falls() {
    let mut sets = vec![quick(), everything()];
    sets.extend(random_sets());
    for set in sets {
        let f = frontier(&set, &LADDER);
        let e = f.entries();
        assert!(!e.is_empty());
        assert_eq!(f.min_width(), e[0].0);
        assert_eq!(f.min_height(), e[e.len() - 1].1);
        for w in e.windows(2) {
            assert!(w[1].0 > w[0].0, "{set:?}: width grows");
            assert!(w[1].1 < w[0].1, "{set:?}: height falls");
        }
    }
}

#[test]
fn the_layout_holds_between_entries() {
    for set in [quick(), everything()] {
        let f = frontier(&set, &LADDER);
        let e = f.entries();
        for k in 0..e.len() {
            let a = e[k].0;
            let next = e.get(k + 1).map_or(a + 200.0, |n| n.0);
            let want = f.for_width(a).places;
            for b in [a + 1e-3, (a + next) / 2.0, next - 1e-3] {
                assert_eq!(f.for_width(b).places, want, "{set:?}: {a} vs {b}");
            }
            // The page is the width that was set, as high as the entry.
            let l = f.for_width((a + next) / 2.0);
            assert_eq!(l.page, Vec2::new((a + next) / 2.0, e[k].1));
        }
        // Below the smallest: the smallest layout.
        let small = f.for_width(f.min_width() - 50.0);
        assert_eq!(small.places, e[0].2);
        assert_eq!(small.page, Vec2::new(e[0].0, e[0].1));
    }
}

#[test]
fn same_input_same_layout() {
    // Fresh builds, past the cache, so no other test's cache use matters.
    let set = everything();
    let a = patterns::build_frontier(&set, &LADDER);
    let b = patterns::build_frontier(&set, &LADDER);
    assert_eq!(a.entries(), b.entries());
    // The cache hands out the same table, and it equals a fresh one.
    let cached = frontier(&set, &LADDER);
    assert!(std::sync::Arc::ptr_eq(&cached, &frontier(&set, &LADDER)));
    assert_eq!(cached.entries(), a.entries());
    // clear_cache makes the next call build again.
    patterns::clear_cache();
    let again = frontier(&set, &LADDER);
    assert!(!std::sync::Arc::ptr_eq(&cached, &again));
    assert_eq!(again.entries(), a.entries());
}

#[test]
fn height_gives_the_narrowest_width() {
    for set in [quick(), everything()] {
        let f = frontier(&set, &LADDER);
        for (w, h, places) in f.entries() {
            let l = f.for_height(*h);
            assert_eq!(l.page, Vec2::new(*w, *h));
            assert_eq!(&l.places, places);
            assert!(f.for_height(h + 0.3).page.x <= *w);
        }
        // Below the smallest: the smallest layout.
        let low = f.for_height(f.min_height() - 10.0);
        assert_eq!(low.page.y, f.min_height());
    }
}

#[test]
fn quick_check_at_full_width_is_low() {
    let p = TestPattern {
        tests: quick(),
        size: PatternSize::Width(294.8),
        ladder: LADDER,
    };
    let l = layout(&p);
    eprintln!("Quick check at 294.8 mm: {} mm high", l.page.y);
    assert_eq!(l.page.x, 294.8);
    // A guard against a packer regression. Measured 2026-12-02: 66.97 mm
    // (the plan's first guess was 110 mm).
    assert!(l.page.y <= 70.0, "{}", l.page.y);
}

#[test]
fn the_table_is_fast_enough() {
    // A fresh build past the cache, so another test filling the cache
    // first cannot make it look faster.
    let set = everything();
    let t = Instant::now();
    let f = patterns::build_frontier(&set, &LADDER);
    let build = t.elapsed();
    eprintln!(
        "Everything with the ladder: {} entries, built in {build:?}",
        f.entries().len()
    );
    assert!(build.as_secs_f64() < 5.0, "{build:?}");
    let (w0, h1) = (f.min_width(), f.min_height());
    let h0 = f.entries()[0].1;
    let t = Instant::now();
    let mut sum = 0.0;
    for k in 0..5_000 {
        let v = f64::from(k) / 5_000.0;
        sum += f.for_width(w0 + v * 600.0).page.y;
        sum += f.for_height(h1 + v * (h0 - h1)).page.x;
    }
    let lookups = t.elapsed();
    eprintln!("10 000 lookups in {lookups:?} ({sum})");
    assert!(lookups.as_secs_f64() < 0.1, "{lookups:?}");
}

#[test]
fn pattern_svg_paths_match_the_layout() {
    let some: BTreeSet<PatternTest> = [PatternTest::Peel, PatternTest::Circles].into();
    for p in [
        TestPattern {
            tests: quick(),
            size: PatternSize::Width(294.8),
            ladder: LADDER,
        },
        TestPattern {
            tests: everything(),
            size: PatternSize::Height(150.0),
            ladder: LADDER,
        },
        TestPattern {
            tests: some,
            size: PatternSize::Width(60.0),
            ladder: LADDER,
        },
    ] {
        let (svg, l) = pattern_svg(&p);
        assert_eq!(l, layout(&p));
        assert!(!svg.contains("text"), "the pattern must need no fonts");
        let import = import_svg(
            svg.as_bytes(),
            std::sync::Arc::new(usvg::fontdb::Database::new()),
        )
        .unwrap();
        let page = import.page_frame_mm;
        assert!(
            (page.width() - l.page.x).abs() < 1e-3 && (page.height() - l.page.y).abs() < 1e-3,
            "{page:?} vs {:?}",
            l.page
        );
        // The same paths, in the same order, as the items moved to their
        // places: what the window draws is what is cut.
        let mut want: Vec<CutPath> = Vec::new();
        for place in &l.places {
            for path in item_paths(place.test, place.index, &p.ladder, place.turned).iter() {
                let mut moved = path.clone();
                moved
                    .path
                    .apply_affine(kurbo::Affine::translate(place.origin.to_vec2()));
                want.push(moved);
            }
        }
        assert_eq!(labels(&import.paths), labels(&want));
        assert_eq!(import.paths.len(), want.len());
        for (a, b) in import.paths.iter().zip(&want) {
            assert_eq!(a.label, b.label);
            let (ra, rb) = (a.path.bounding_box(), b.path.bounding_box());
            assert!(
                (ra.x0 - rb.x0).abs() < 1e-3
                    && (ra.y0 - rb.y0).abs() < 1e-3
                    && (ra.x1 - rb.x1).abs() < 1e-3
                    && (ra.y1 - rb.y1).abs() < 1e-3,
                "{:?}: {ra:?} vs {rb:?}",
                a.label
            );
        }
    }
}

// ---------------------------------------------------------------- commands

/// The pattern the `tools.test_patterns` bridge makes for `layout` on a
/// cutting area `width` mm wide (Task 6 replaces the layout parameter).
fn bridge_pattern(layout: SheetLayout, width: f64) -> TestPattern {
    match layout {
        SheetLayout::Square => TestPattern {
            tests: Preset::Everything.tests(false),
            size: PatternSize::Width(280.0),
            ladder: LADDER,
        },
        SheetLayout::Strip => TestPattern {
            tests: quick(),
            size: PatternSize::Width(width),
            ladder: LADDER,
        },
    }
}

/// A session whose plotter is the Cameo 2 with one more medium: a roll
/// fed without a mat, `width` mm wide, selected.
fn narrow_roll_session(dir: &tempfile::TempDir, width: f64) -> Session {
    let plotters = dir.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("narrow.toml"),
        format!(
            "id = \"narrow\"\nname = \"Narrow\"\ninherits = \"silhouette-cameo-2\"\n\
             media = [{{ id = \"roll\", name = \"Roll\", kind = \"NoMat\", width_mm = {width:.1}, \
             height_mm = 1000.0, calibrated = false, grid = {{ origin_x_mm = 0.0, \
             origin_y_mm = 0.0, width_mm = {width:.1}, height_mm = 1000.0 }} }}]\n"
        ),
    )
    .unwrap();
    let mut s = session(dir);
    run(&mut s, "job.set_plotter", json!({ "id": "narrow" }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    s
}

#[test]
fn without_a_mat_the_strip_follows_the_cutting_area() {
    // The preset roll without a mat: the strip is as wide as its cutting
    // area.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(state["mat"]["kind"], "no_mat");
    let area = &state["cutting_area_mm"];
    let width = area["x1"].as_f64().unwrap() - area["x0"].as_f64().unwrap();
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    assert_eq!(r["width_mm"].as_f64().unwrap(), width, "{r}");
    // A wider roll, a wider strip.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 500.0);
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    assert_eq!(r["width_mm"].as_f64().unwrap(), 490.0, "{r}");
    // A narrow roll (cutting area 140 mm): the pattern fits it, never
    // narrower than its widest test.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 150.0);
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    let min = frontier(&quick(), &LADDER).min_width();
    assert!(min <= 140.0, "{min}");
    assert_eq!(r["width_mm"].as_f64().unwrap(), 140.0, "{r}");
}

#[test]
#[ignore = "Task 7 moves this caller: the Quick check now fits a 140 mm area, so no larger_than_area issue; Task 7 tests the new hint"]
fn the_strip_says_it_needs_200_mm_of_cutting_width() {
    // The command and the window say it before the strip is made.
    let description = registry::get("tools.test_patterns").unwrap().description();
    assert!(
        description.contains("at least 200 mm of cutting width"),
        "{description}"
    );
    // On a narrower roll the strip keeps its size, and the refusal says
    // why instead of offering to scale the tests.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 150.0);
    run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], false, "{r}");
    let issue = r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "larger_than_area")
        .unwrap_or_else(|| panic!("{r}"));
    let hint = issue["hint"].as_str().unwrap();
    assert!(
        hint.contains("test strip") && hint.contains("200 mm"),
        "{hint}"
    );
    assert!(issue["fixes"].as_array().unwrap().is_empty(), "{issue}");
}

#[test]
fn tools_test_patterns_takes_a_layout() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let out = tempfile::tempdir().unwrap();
    for (layout, name) in [("strip", "strip.svg"), ("square", "square.svg")] {
        let path = out.path().join(name);
        let r = run(
            &mut s,
            "tools.test_patterns",
            json!({ "layout": layout, "add_to_document": false, "svg_path": path }),
        );
        assert_eq!(r["layout"], json!(layout));
        let want = match layout {
            "strip" => {
                pattern_svg(&bridge_pattern(
                    SheetLayout::Strip,
                    r["width_mm"].as_f64().unwrap(),
                ))
                .0
            }
            _ => pattern_svg(&bridge_pattern(SheetLayout::Square, 0.0)).0,
        };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), want);
    }
    // The default is the square sheet.
    let r = run(&mut s, "tools.test_patterns", json!({}));
    assert_eq!(r["layout"], json!("square"));
    assert_eq!(r["width_mm"], json!(280.0));
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "layout": "round" }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    // The schema names both layouts.
    let schema = registry::get("tools.test_patterns")
        .unwrap()
        .params_schema();
    let text = serde_json::to_string(&schema).unwrap();
    assert!(text.contains("strip") && text.contains("square"), "{text}");
}

#[test]
fn the_sheet_brings_its_reading_guide_into_the_notes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(
        &mut s,
        "document.append_notes",
        json!({ "text": "Blue vinyl, shiny side up." }),
    );
    run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    let notes = s.doc().document.notes.clone();
    assert!(notes.starts_with("Blue vinyl, shiny side up."), "{notes}");
    assert!(notes.contains(&patterns::guide_text(&[1, 2, 3, 4, 5, 6])));
    assert!(notes.contains(patterns::GUIDE_TITLE));
    assert!(!notes.contains("Overcut pair"), "the strip has no test 7");
    // Twice the same sheet: the guide is there once.
    run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    assert_eq!(s.doc().document.notes, notes);
    assert!(!notes.contains('\u{2014}'));
}

#[test]
fn each_guide_line_names_a_setting() {
    for t in &patterns::GUIDE {
        assert!(!t.lines.is_empty(), "test {}", t.number);
        for l in t.lines {
            // The ladder's own setting is its start force: "start the
            // ladder lower" names the ladder, not the material's force.
            let names_the_ladder = t.number == 10 && l.fix.contains("ladder");
            assert!(
                names_the_ladder || l.fix.to_lowercase().contains(l.setting.name()),
                "test {}: {:?} does not name {}",
                t.number,
                l.fix,
                l.setting.name()
            );
            assert!(!l.fix.contains('\u{2014}') && !l.seen.contains('\u{2014}'));
        }
        assert!(!t.look.contains('\u{2014}'));
    }
    let numbers: Vec<u8> = patterns::GUIDE.iter().map(|t| t.number).collect();
    assert_eq!(numbers, (1..=10).collect::<Vec<u8>>());
    // Force and speed live in the material, offset in the plotter.
    use patterns::GuideSetting as G;
    assert!(G::Force.in_material() && G::Speed.in_material() && G::Overcut.in_material());
    assert!(!G::BladeOffset.in_material() && !G::Scale.in_material());
}

#[test]
fn the_overcut_pair_cuts_one_square_without_overcut() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    let main = r["id"].as_u64().unwrap();
    let zero = r["no_overcut_id"].as_u64().unwrap();
    let doc = &s.doc().document;
    assert_eq!(doc.objects.len(), 2);
    let z = doc.get(flatcraft_core::document::ObjectId(zero)).unwrap();
    assert_eq!(z.name, "Test patterns, no overcut");
    assert_eq!(z.cut.overcut_mm, Some(0.0));
    let m = doc.get(flatcraft_core::document::ObjectId(main)).unwrap();
    assert_eq!(m.cut.overcut_mm, None);
    // Both lie where they lie on the sheet: the pair side by side.
    let zb = bounds(&z.placed_paths()).unwrap();
    let ob = bounds_of(
        &m.placed_paths()
            .iter()
            .filter(|p| p.label.as_deref() == Some("flatcraft-sheet-7-overcut-material"))
            .collect::<Vec<_>>(),
    );
    assert!((ob.x0 - zb.x1 - 10.0).abs() < 1e-3 && (ob.y0 - zb.y0).abs() < 1e-3);
    // The two are one group, and one undo step.
    let group = r["group_id"].as_u64().unwrap();
    assert!(
        doc.tree()
            .is_group(flatcraft_core::document::ObjectId(group))
    );
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn the_overcut_pair_guide_holds_for_mirrored_material() {
    // A side swaps when the material is cut mirrored: wherever the overcut
    // pair's guide names a side it names the mirrored case too, in the
    // guide (the card and the notes share it) and in the command's
    // description.
    let mirrored = "the right one when your material is cut mirrored";
    let guide = patterns::GUIDE.iter().find(|t| t.number == 7).unwrap();
    assert!(guide.look.contains(mirrored), "{}", guide.look);
    // (The F of test 4 names sides on purpose: it is the mirror check.)
    let texts = std::iter::once(guide.look).chain(guide.lines.iter().map(|l| l.seen));
    for text in texts {
        let sided = text.contains("left") || text.contains("right");
        assert!(!sided || text.contains("mirrored"), "{text}");
    }
    let notes = patterns::guide_text(&[7]);
    assert!(notes.contains(mirrored), "{notes}");
    let description = registry::get("tools.test_patterns").unwrap().description();
    assert!(description.contains("mirrored"), "{description}");
}

#[test]
fn the_test_shape_is_the_peel_test() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_shape", json!({}));
    let o = &s.doc().document.objects[0];
    assert_eq!(o.name, patterns::TEST_SHAPE_NAME);
    let mut boxes: Vec<Rect> = o.geometry.iter().map(|p| p.path.bounding_box()).collect();
    boxes.sort_by(|a, b| a.x0.total_cmp(&b.x0).then(b.width().total_cmp(&a.width())));
    assert_eq!(boxes.len(), 4, "{boxes:?}");
    let (sq1, tri, sq2, circle) = (boxes[0], boxes[1], boxes[2], boxes[3]);
    for sq in [sq1, sq2] {
        assert!((sq.width() - 20.0).abs() < 1e-3 && (sq.height() - 20.0).abs() < 1e-3);
    }
    assert!((tri.width() - 10.0).abs() < 1e-3 && (tri.height() - 10.0).abs() < 1e-3);
    assert!((circle.width() - 12.0).abs() < 1e-3 && (circle.height() - 12.0).abs() < 1e-3);
    // Each inner shape sits in the middle of its square.
    assert!((tri.center() - sq1.center()).hypot() < 1e-3);
    assert!((circle.center() - sq2.center()).hypot() < 1e-3);
    // The triangle is a closed triangle.
    let tri_path = o
        .geometry
        .iter()
        .find(|p| (p.path.bounding_box().width() - 10.0).abs() < 1e-3)
        .unwrap();
    let corners = tri_path
        .path
        .elements()
        .iter()
        .filter(|e| matches!(e, PathEl::LineTo(_) | PathEl::MoveTo(_)))
        .count();
    assert!((3..=4).contains(&corners));
    // The pattern's peel test is the same shape.
    let peel = bounds_of(&labelled(
        &item_paths(PatternTest::Peel, 0, &LADDER, false),
        "1-peel",
    ));
    let shape = bounds(&o.geometry).unwrap();
    assert!(
        (peel.width() - shape.width()).abs() < 1e-3
            && (peel.height() - shape.height()).abs() < 1e-3
    );
    // It is told apart from the sheet: the sheet is no test shape, and the
    // test shape has no sheet tests.
    assert!(patterns::sheet_tests(o.geometry.iter()).is_empty());
}

#[test]
fn the_sheet_cuts_inner_shapes_before_their_square() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    let o = &s.doc().document.objects[0];
    let peel: Vec<usize> = o
        .geometry
        .iter()
        .enumerate()
        .filter(|(_, p)| p.label.as_deref() == Some("flatcraft-sheet-1-peel"))
        .map(|(i, _)| i)
        .collect();
    assert_eq!(peel.len(), 4);
    let result = job::build(&s).unwrap();
    // (position in the cut order, box) of the peel toolpaths. The peel
    // test may lie turned, so the pairs are found by their boxes.
    let rings: Vec<(usize, Rect)> = result
        .plan
        .toolpaths
        .iter()
        .enumerate()
        .filter(|(_, t)| t.source.object == o.id && peel.contains(&t.source.path_index))
        .map(|(k, t)| {
            let r = t
                .points
                .iter()
                .fold(Rect::from_points(t.points[0], t.points[0]), |r, p| {
                    r.union_pt(*p)
                });
            (k, r)
        })
        .collect();
    assert_eq!(rings.len(), 4, "{rings:?}");
    type Ring = (usize, Rect);
    let (inner, outer): (Vec<&Ring>, Vec<&Ring>) = rings.iter().partition(|r| r.1.width() < 15.0);
    assert_eq!((inner.len(), outer.len()), (2, 2), "{rings:?}");
    for i in &inner {
        let o = outer
            .iter()
            .find(|o| o.1.contains(i.1.center()))
            .unwrap_or_else(|| panic!("{rings:?}"));
        assert!(i.0 < o.0, "the inner shape must be cut first: {rings:?}");
    }
}

/// Builds the sheet job and checks the F in device units: 20 mm tall, stem on
/// the left spanning the full height, a long top arm above a shorter middle
/// arm, both pointing to larger device x.
fn f_check(s: &Session) -> Result<(), String> {
    let result = job::build(s).map_err(|e| e.to_string())?;
    let sheet = &s.doc().document.objects[0];
    let paths = sheet.placed_paths();
    let f_index = paths
        .iter()
        .position(|p| p.label.as_deref() == Some("flatcraft-sheet-4-f"))
        .ok_or("no f-glyph path")?;
    if !result
        .job
        .listing
        .iter()
        .any(|l| l.note.contains("[flatcraft-sheet-4-f]"))
    {
        return Err("no listing note names f-glyph".into());
    }
    let plotter = s
        .profiles
        .plotter(&s.doc().document.job.plotter_id)
        .map_err(|e| e.to_string())?;
    let media = plotter
        .media
        .iter()
        .find(|m| m.id == s.doc().document.job.media_id)
        .ok_or("no media")?;
    let pts: Vec<_> = result
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.source.object == sheet.id && t.source.path_index == f_index)
        .flat_map(|t| t.points.iter().map(|p| to_device(*p, &plotter, media)))
        .collect();
    if pts.len() < 10 {
        return Err("too few F points".into());
    }
    let min_x = pts.iter().map(|p| p.x).min().unwrap();
    let min_y = pts.iter().map(|p| p.y).min().unwrap();
    let max_y = pts.iter().map(|p| p.y).max().unwrap();
    let mm = |v: f64| (v * plotter.units_per_mm).round() as i32;
    if (max_y - min_y - mm(20.0)).abs() > 1 {
        return Err("F is not 20 mm tall".into());
    }
    // Arm tips: the largest x in the band of each arm.
    let band_max_x = |from_mm: f64, to_mm: f64| {
        pts.iter()
            .filter(|p| p.y >= min_y + mm(from_mm) - 1 && p.y <= min_y + mm(to_mm) + 1)
            .map(|p| p.x)
            .max()
            .unwrap()
    };
    let top_arm_x = band_max_x(0.0, 4.0);
    let mid_arm_x = band_max_x(8.0, 12.0);
    let first_y = |x: i32| pts.iter().filter(|p| p.x == x).map(|p| p.y).min().unwrap();
    // Stem on the left, the arms point right.
    if !(min_x < top_arm_x && min_x < mid_arm_x) {
        return Err("stem is not left of the arms".into());
    }
    if top_arm_x - min_x < mm(13.0) {
        return Err("top arm is not 14 mm wide".into());
    }
    if mid_arm_x - min_x < mm(10.0) || mid_arm_x >= top_arm_x {
        return Err("middle arm is not shorter than the top arm".into());
    }
    // The stem spans the full height at the left edge.
    let stem_ys: Vec<i32> = pts
        .iter()
        .filter(|p| p.x <= min_x + 1)
        .map(|p| p.y)
        .collect();
    if !(stem_ys.contains(&min_y) && stem_ys.contains(&max_y)) {
        return Err("stem does not span the full height".into());
    }
    // Top arm above the middle arm.
    if first_y(top_arm_x) >= first_y(mid_arm_x) {
        return Err("top arm is not above the middle arm".into());
    }
    Ok(())
}

#[test]
fn f_glyph_is_not_mirrored_in_device_space() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    f_check(&s).unwrap();
}

/// A session whose plotter is the file output profile with one axis mirrored.
fn mirrored_session(dir: &tempfile::TempDir, axis: &str) -> Session {
    let plotters = dir.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("mirrored.toml"),
        format!(
            "id = \"mirrored\"\nname = \"Mirrored\"\ninherits = \"file-output-gpgl-cameo2\"\n[axis]\n{axis} = true\n"
        ),
    )
    .unwrap();
    let mut s = session(dir);
    run(&mut s, "job.set_plotter", json!({ "id": "mirrored" }));
    s
}

#[test]
fn f_glyph_check_fails_when_mirrored() {
    for axis in ["mirror_x", "mirror_y"] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = mirrored_session(&dir, axis);
        let profile = s.profiles.plotter("mirrored").unwrap();
        assert_eq!(
            (profile.axis.mirror_x, profile.axis.mirror_y),
            (axis == "mirror_x", axis == "mirror_y")
        );
        run(&mut s, "tools.test_patterns", json!({}));
        assert!(f_check(&s).is_err(), "{axis}: the check must fail");
    }
}

fn decode_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).unwrap();
    (img.width(), img.height())
}

#[test]
fn preview_png_decodes() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    for (kind, max_px) in [
        (PreviewKind::Canvas, 512),
        (PreviewKind::Path, 512),
        (PreviewKind::Canvas, 64),
        (PreviewKind::Path, 777),
    ] {
        let png = render_png(&s, kind, max_px).unwrap();
        let (w, h) = decode_size(&png);
        assert_eq!(w.max(h), max_px, "{kind:?}");
        assert!(w.min(h) > 0);
    }
}

#[test]
fn preview_canvas_works_on_an_empty_document_and_path_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = render_png(&s, PreviewKind::Canvas, 200).unwrap();
    assert_eq!(decode_size(&png).0.max(decode_size(&png).1), 200);
    assert!(matches!(
        render_png(&s, PreviewKind::Path, 200),
        Err(CommandError::Refused(_))
    ));
}

#[test]
fn canvas_preview_draws_the_object_in_its_colour() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="10" y="10" width="80" height="80" fill="#ff0000"/></svg>"##;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "red" }),
    );
    let png = render_png(&s, PreviewKind::Canvas, 400).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgba8();
    assert!(
        img.pixels()
            .any(|p| p.0[0] > 200 && p.0[1] < 80 && p.0[2] < 80),
        "no red pixel"
    );
}

/// The first travel move starts at the 0,0 of the grid. The path preview
/// marks that point and labels it "H" (home), so the dashed line that
/// leaves it is not a mystery.
#[test]
fn path_preview_labels_the_travel_from_the_origin() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="150" y="150" width="20" height="20"/></svg>"##;
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "far" }),
    );
    let mat = run(&mut s, "document.state", json!({}))["mat"].clone();
    let (w, h) = (
        mat["width_mm"].as_f64().unwrap(),
        mat["height_mm"].as_f64().unwrap(),
    );
    let max_px = 1024;
    let scale = f64::from(max_px) / w.max(h);
    let ox = mat["grid"]["origin_x_mm"].as_f64().unwrap() * scale;
    let oy = mat["grid"]["origin_y_mm"].as_f64().unwrap() * scale;
    let png = render_png(&s, PreviewKind::Path, max_px).unwrap();
    let img = image::load_from_memory(&png).unwrap().to_rgba8();
    // Label pixels (the mat's contrast colour) within 30 px right of and
    // below the origin.
    let hex = mat["color"].as_str().unwrap();
    let byte = |k: usize| u8::from_str_radix(&hex[1 + 2 * k..3 + 2 * k], 16).unwrap();
    let want = flatcraft_core::colour::contrast_colour([byte(0), byte(1), byte(2)]);
    let label = (0..30u32)
        .flat_map(|dy| (0..30u32).map(move |dx| (dx, dy)))
        .filter(|&(dx, dy)| {
            let p = img.get_pixel(ox as u32 + dx, oy as u32 + dy).0;
            (0..3).all(|c| p[c].abs_diff(want[c]) <= 2)
        })
        .count();
    assert!(label > 0, "no label at the origin ({ox}, {oy})");
}

#[test]
fn preview_command_returns_base64_png() {
    use base64::Engine;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "tools.test_patterns", json!({}));
    let r = run(
        &mut s,
        "document.preview",
        json!({ "kind": "canvas", "max_px": 300 }),
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(r["png_base64"].as_str().unwrap())
        .unwrap();
    let (w, h) = decode_size(&bytes);
    assert_eq!(w.max(h), 300);
    assert_eq!(r["width"].as_u64().unwrap(), u64::from(w));
    assert_eq!(r["height"].as_u64().unwrap(), u64::from(h));
    // Default max_px is 1024.
    let r = run(&mut s, "document.preview", json!({ "kind": "path" }));
    assert_eq!(
        r["width"]
            .as_u64()
            .unwrap()
            .max(r["height"].as_u64().unwrap()),
        1024
    );
    assert!(!s.doc().undo.can_redo());
}

#[test]
fn preview_command_checks_max_px() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    for px in [63, 4097, 0] {
        let e = s
            .execute(
                "document.preview",
                json!({ "kind": "canvas", "max_px": px }),
                Origin::User,
            )
            .unwrap_err();
        assert!(matches!(e, CommandError::InvalidParams(_)), "{px}");
    }
    for px in [64, 4096] {
        run(
            &mut s,
            "document.preview",
            json!({ "kind": "canvas", "max_px": px }),
        );
    }
    let e = s
        .execute(
            "document.preview",
            json!({ "kind": "canvas", "bogus": 1 }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)));
    assert!(
        !registry::get("document.preview")
            .unwrap()
            .mutates_document()
    );
}

#[test]
fn test_patterns_adds_a_centred_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    let id = r["id"].as_u64().unwrap();
    assert!(r.get("svg_path").is_none());
    let doc = &s.doc().document;
    // The sheet, and its square cut without overcut.
    assert_eq!(doc.objects.len(), 2);
    let o = &doc.objects[0];
    assert_eq!(o.id.0, id);
    assert_eq!(o.name, "Test patterns");
    // The 280 mm wide page is centred in the cutting area (5..299.8 by
    // 5..299.8 on the 12 inch mat).
    let page = layout(&bridge_pattern(SheetLayout::Square, 0.0)).page;
    let b = o.placed_paths();
    let b = bounds(&b).unwrap();
    // The tests start at the margin, so on the mat 4 mm inside the centred page.
    let centre = (5.0 + 299.8) / 2.0;
    assert!(
        (b.x0 - (centre - page.x / 2.0 + MARGIN_MM)).abs() < 1e-3,
        "{b:?}"
    );
    assert!(
        (b.y0 - (centre - page.y / 2.0 + MARGIN_MM)).abs() < 1e-3,
        "{b:?}"
    );
    assert!(s.doc().undo.can_undo());
}

#[test]
fn test_patterns_writes_the_svg_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("sheet.svg");
    let r = run(
        &mut s,
        "tools.test_patterns",
        json!({ "add_to_document": false, "svg_path": path }),
    );
    assert!(r.get("id").is_none());
    assert_eq!(r["svg_path"].as_str().unwrap(), path.to_str().unwrap());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        pattern_svg(&bridge_pattern(SheetLayout::Square, 0.0)).0
    );
    assert!(s.doc().document.objects.is_empty());
    // Only a file was written: the document is unchanged.
    assert!(!s.doc().undo.can_undo());
    assert!(!s.doc().dirty);
    let leftovers: Vec<_> = std::fs::read_dir(out.path()).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "no temp file is left");
}

#[test]
fn test_patterns_refuses_agent_writes_into_the_config_dir() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let path = dir.path().join("sheet.svg");
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "add_to_document": false, "svg_path": path }),
            Origin::Agent,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e}");
    assert!(!path.exists());
    // The person may.
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "add_to_document": false, "svg_path": path }),
    );
    assert!(path.exists());
}

#[test]
fn test_patterns_needs_something_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "add_to_document": false }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)));
}

#[test]
fn preview_draws_a_skipped_object_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(
        &mut s,
        "object.import_svg",
        json!({
            "svg": r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect x="5" y="5" width="30" height="30" fill="none" stroke="#000" stroke-width="1"/></svg>"##,
            "name": "box"
        }),
    );
    let id = r["id"].as_u64().unwrap();
    // The ink of the object: the darkest pixel sum over the image.
    let ink = |s: &Session| -> (u64, Vec<u8>) {
        let png = render_png(s, PreviewKind::Canvas, 600).unwrap();
        let pm = tiny_skia::Pixmap::decode_png(&png).unwrap();
        let dark = pm
            .pixels()
            .iter()
            .map(|p| 3 * 255 - u64::from(p.red()) - u64::from(p.green()) - u64::from(p.blue()))
            .sum::<u64>();
        (dark, png)
    };
    let (cut_ink, cut_png) = ink(&s);
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [id], "cut": false }),
    );
    let (skip_ink, skip_png) = ink(&s);
    assert_ne!(cut_png, skip_png);
    // Dimmed and dashed: clearly less ink than the cut object, but still drawn.
    let empty_ink = {
        run(
            &mut s,
            "object.set_visible",
            json!({ "ids": [id], "visible": false }),
        );
        ink(&s).0
    };
    assert!(skip_ink > empty_ink, "{skip_ink} {empty_ink}");
    assert!(
        skip_ink - empty_ink < (cut_ink - empty_ink) * 3 / 4,
        "{cut_ink} {skip_ink} {empty_ink}"
    );
}

#[test]
fn the_square_sheet_as_a_file_needs_no_cutting_area() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    // The plotter is gone: there is no cutting area.
    s.doc_mut().document.job.plotter_id = "gone".into();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("sheet.svg");
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "add_to_document": false, "svg_path": path }),
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        pattern_svg(&bridge_pattern(SheetLayout::Square, 0.0)).0
    );
    // The strip takes its width from the cutting area, so it needs one.
    assert!(
        s.execute(
            "tools.test_patterns",
            json!({ "layout": "strip", "add_to_document": false, "svg_path": path }),
            Origin::User,
        )
        .is_err()
    );
}
