//! The test pattern: its tests as items, the width table, the SVG, the
//! guide, and preview rendering.

use std::collections::BTreeSet;
use std::time::Instant;

use flatcraft_core::document::{ObjectId, Tool};
use flatcraft_core::geometry::{CutPath, bounds};
use flatcraft_core::test_pattern::{Ladder, PatternSize, PatternTest, Preset, TestPattern};
use flatcraft_device::ProfileStore;
use flatcraft_device::gpgl::quantize::to_device;
use flatcraft_engine::job;
use flatcraft_engine::patterns::{
    self, GAP_MM, Item, ItemPlace, Layout, MARGIN_MM, NUMBER_GAP_MM, NUMBER_MM, TIP_ANGLES,
    frontier, item_paths, items, layout, number_labels, pattern_svg,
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
    flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
        .save(dir.path())
        .unwrap();
    let prefs = Preferences::default();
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
    Preset::QuickCheck.tests(true)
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
fn every_test_keeps_its_labels_and_cuts_no_number() {
    for t in PatternTest::ALL {
        for index in 0..parts_of(t) {
            for turned in [false, true] {
                if turned && !t.may_turn() {
                    continue;
                }
                let paths = item_paths(t, index, &LADDER, turned, true);
                assert!(!paths.is_empty(), "{t:?} {index}");
                for p in paths.iter() {
                    let l = p.label.as_deref().unwrap();
                    assert_eq!(patterns::test_number(l), Some(t.number()), "{l}");
                }
                let ls = labels(&paths);
                assert!(!ls.iter().any(|l| l.ends_with("-number")), "{ls:?}");
            }
        }
    }
    let ls = |t, i| labels(&item_paths(t, i, &LADDER, false, true));
    // The tips are four items of two, in angle order.
    for (index, pair) in [[15, 30], [45, 60], [90, 120], [150, 170]]
        .into_iter()
        .enumerate()
    {
        let tips = ls(PatternTest::Tips, index as u8);
        let want: BTreeSet<String> = pair.iter().map(|a| format!("6-tip-{a}")).collect();
        assert_eq!(tips, want, "tips item {index}");
    }
    let want = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    assert_eq!(ls(PatternTest::Details, 0), want(&["3-slits", "3-bars"]));
    assert_eq!(
        ls(PatternTest::Details, 1),
        want(&["3-islands", "3-letters"])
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
    // The packed box is the real geometry and the room for the number:
    // what the window draws and what is cut lies exactly in it, right of
    // the room the on-screen number takes (its digits and 2 mm).
    let all: BTreeSet<PatternTest> = PatternTest::ALL.into();
    for item in items(&all, &LADDER) {
        for (turned, size) in [(false, Some(item.size)), (true, item.turned_size)] {
            let Some(size) = size else { continue };
            let b = bounds(&item_paths(item.test, item.index, &LADDER, turned, true)).unwrap();
            let room = b.x0;
            assert!(
                room > NUMBER_GAP_MM
                    && room < NUMBER_GAP_MM + 2.0 * NUMBER_MM
                    && b.y0.abs() < 1e-3
                    && (b.x1 - size.x).abs() < 1e-3
                    && b.y1 <= size.y + 1e-3
                    && ((b.y1 - size.y).abs() < 1e-3 || b.height() < NUMBER_MM + 0.3),
                "{:?} {} turned {turned}: {b:?} vs {size:?}",
                item.test,
                item.index
            );
            // Without the room (a single test), the box is the test.
            let bare = bounds(&item_paths(item.test, item.index, &LADDER, turned, false)).unwrap();
            assert!(
                bare.x0.abs() < 1e-3
                    && bare.y0.abs() < 1e-3
                    && (bare.width() - b.width()).abs() < 1e-3
                    && (bare.height() - b.height()).abs() < 1e-3,
                "{:?} {} turned {turned}: {bare:?} vs {b:?}",
                item.test,
                item.index
            );
        }
    }
}

/// A pattern of `tests` with the given places, for [`number_labels`].
fn placed(tests: &[PatternTest], places: Vec<ItemPlace>) -> (TestPattern, Layout) {
    let p = TestPattern {
        tests: tests.iter().copied().collect(),
        size: PatternSize::Width(300.0),
        ladder: LADDER,
    };
    (
        p,
        Layout {
            page: Vec2::new(300.0, 300.0),
            places,
        },
    )
}

#[test]
fn numbers_stay_upright_when_a_test_turns() {
    let at = |turned| ItemPlace {
        test: PatternTest::Peel,
        index: 0,
        origin: Point::new(10.0, 20.0),
        turned,
    };
    let tests = [PatternTest::Peel, PatternTest::Mirror];
    let (p, plain_l) = placed(&tests, vec![at(false)]);
    let (_, turned_l) = placed(&tests, vec![at(true)]);
    let plain = number_labels(&p, &plain_l);
    let turned = number_labels(&p, &turned_l);
    assert_eq!(plain.len(), 1);
    assert_eq!(turned.len(), 1);
    let (a, b) = (plain[0].1, turned[0].1);
    assert_eq!(plain[0].0, 1);
    assert_eq!(turned[0].0, 1);
    assert!(
        (a.width() - b.width()).abs() < 1e-9 && (a.height() - b.height()).abs() < 1e-9,
        "{a:?} {b:?}"
    );
    let paths = |turned| item_paths(PatternTest::Peel, 0, &LADDER, turned, true);
    let size = |paths: &[CutPath], l: &str| {
        let b = bounds_of(&labelled(paths, l));
        Vec2::new(b.width(), b.height())
    };
    // (The importer works in f32: 1e-4 mm is far below a blade's width.)
    let (pa, pb) = (size(&paths(false), "1-peel"), size(&paths(true), "1-peel"));
    assert!(
        (pa.x - pb.y).abs() < 1e-4 && (pa.y - pb.x).abs() < 1e-4,
        "{pa:?} {pb:?}"
    );
    // The number stays left of the test, at its top.
    let turned_paths = paths(true);
    let tb = bounds_of(&labelled(&turned_paths, "1-peel")) + Vec2::new(10.0, 20.0);
    assert!(b.x1 < tb.x0 && (b.y0 - tb.y0).abs() < 1e-4, "{b:?} {tb:?}");
    // A quarter turn clockwise: the first square (the one with the
    // triangle) ends up on top, the one with the circle below it.
    let inner = |size: f64| {
        labelled(&turned_paths, "1-peel")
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
    let paths = item_paths(PatternTest::ForceLadder, 0, &LADDER, false, true);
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
    let one = |t| item_paths(t, 0, &LADDER, false, true);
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
fn every_item_has_its_number_left_of_it_on_screen_only() {
    // Every preset, Everything with the force ladder too.
    let mut sets: Vec<BTreeSet<PatternTest>> = vec![PatternTest::ALL.into()];
    for available in [false, true] {
        sets.extend(Preset::ALL.map(|pr| pr.tests(available)));
    }
    for tests in sets {
        let p = TestPattern {
            tests: tests.clone(),
            size: PatternSize::Width(300.0),
            ladder: LADDER,
        };
        let (svg, l) = pattern_svg(&p);
        // No cut path carries a test number: no number group, and every
        // path belongs to a test part.
        assert!(!svg.contains("-number"), "{tests:?}: {svg}");
        let labels_ = number_labels(&p, &l);
        if tests.len() < 2 {
            assert!(labels_.is_empty(), "{tests:?}: a single test has no number");
            continue;
        }
        // One number per placed item, turned items too.
        assert_eq!(labels_.len(), l.places.len(), "{tests:?}");
        for ((n, rect), place) in labels_.iter().zip(&l.places) {
            assert_eq!(*n, place.test.number());
            // About 4 mm high, where the digits sat: left of its test,
            // 2 mm away, at its top.
            assert!((rect.height() - NUMBER_MM).abs() < 0.3, "{n}: {rect:?}");
            assert!(
                rect.width() > 0.5 && rect.width() < 2.0 * NUMBER_MM,
                "{n}: {rect:?}"
            );
            let paths = item_paths(place.test, place.index, &LADDER, place.turned, true);
            let tb = bounds(&paths).unwrap() + place.origin.to_vec2();
            assert!(
                (tb.x0 - rect.x1 - NUMBER_GAP_MM).abs() < 1e-3
                    && (rect.y0 - tb.y0).abs() < 1e-3
                    && (rect.x0 - place.origin.x).abs() < 1e-9,
                "{n}: number {rect:?}, test {tb:?}"
            );
        }
        // The one- and two-digit numbers: "10" is wider than "1".
        if tests.contains(&PatternTest::ForceLadder) {
            let w = |k: u8| labels_.iter().find(|(n, _)| *n == k).unwrap().1.width();
            assert!(w(10) > w(1), "{labels_:?}");
        }
    }
}

#[test]
fn rulers_are_twelve_separate_paths_with_10_mm_ticks() {
    for (test, label, along_x) in [
        (PatternTest::RulerX, "5-ruler-x", true),
        (PatternTest::RulerY, "5-ruler-y", false),
    ] {
        let paths = item_paths(test, 0, &LADDER, false, true);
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
        .flat_map(|i| item_paths(PatternTest::Tips, i, &LADDER, false, true).to_vec())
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
fn the_table_has_entries_and_answers_lookups() {
    // A fresh build past the cache. No clock: the speed is `the_table_is_fast_enough`.
    let set = everything();
    let f = patterns::build_frontier(&set, &LADDER);
    assert!(!f.entries().is_empty());
    let (w0, h1) = (f.min_width(), f.min_height());
    let h0 = f.entries()[0].1;
    let n = f.for_width(w0).places.len();
    assert!(n > 0);
    for k in 0..50 {
        let v = f64::from(k) / 50.0;
        // Every answer holds all the items and is as high as one table entry.
        let wide = f.for_width(w0 + v * 600.0);
        assert_eq!(wide.places.len(), n);
        assert!(
            (h1 - 1e-9..=h0 + 1e-9).contains(&wide.page.y),
            "{}",
            wide.page.y
        );
        let high = f.for_height(h1 + v * (h0 - h1));
        assert_eq!(high.places.len(), n);
        assert!(high.page.x >= w0 - 1e-9, "{}", high.page.x);
    }
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft-engine --test all patterns:: -- --ignored"]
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
        TestPattern {
            tests: [PatternTest::Peel].into(),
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
            for path in item_paths(
                place.test,
                place.index,
                &p.ladder,
                place.turned,
                patterns::labelled(&p.tests),
            )
            .iter()
            {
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

/// A pattern of `tests`, 200 mm wide.
fn tp<const N: usize>(tests: [PatternTest; N]) -> TestPattern {
    TestPattern {
        tests: tests.into(),
        size: PatternSize::Width(200.0),
        ladder: LADDER,
    }
}

#[test]
fn a_single_test_has_no_number_and_two_keep_theirs_on_screen() {
    let one = tp([PatternTest::Peel]);
    let (svg, l) = pattern_svg(&one);
    assert!(svg.contains("flatcraft-sheet-1-peel"), "{svg}");
    assert!(number_labels(&one, &l).is_empty());
    let two = tp([PatternTest::Peel, PatternTest::Mirror]);
    let (svg, l) = pattern_svg(&two);
    assert!(!svg.contains("-number"), "{svg}");
    let numbers: Vec<u8> = number_labels(&two, &l).iter().map(|(n, _)| *n).collect();
    assert_eq!(numbers, vec![1, 4]);
    // Both rulers are two switches, so they keep their numbers.
    let rulers = tp([PatternTest::RulerX, PatternTest::RulerY]);
    let (_, l) = pattern_svg(&rulers);
    assert_eq!(number_labels(&rulers, &l).len(), 2);
    assert!(patterns::labelled(
        &[PatternTest::Peel, PatternTest::Mirror].into()
    ));
    assert!(!patterns::labelled(&[PatternTest::Peel].into()));
    // The bare peel test is 45 x 20 mm, its page 53 x 28 mm.
    let list = items(&[PatternTest::Peel].into(), &LADDER);
    assert_eq!(list.len(), 1);
    assert!(
        (list[0].size - Vec2::new(45.0, 20.0)).hypot() < 1e-6,
        "{list:?}"
    );
    let f = frontier(&[PatternTest::Peel].into(), &LADDER);
    assert!((f.min_height() - 28.0).abs() < 1e-6, "{}", f.min_height());
    assert!((f.min_width() - 28.0).abs() < 1e-6, "{}", f.min_width());
}

#[test]
fn an_item_with_number_room_is_never_reused_for_a_single_test() {
    let x0 = |turned, labelled| {
        bounds(&item_paths(PatternTest::Peel, 0, &LADDER, turned, labelled))
            .unwrap()
            .x0
    };
    let roomy = x0(false, true);
    let bare = x0(false, false);
    assert!(roomy > NUMBER_GAP_MM, "{roomy}");
    // The bare item starts at (0, 0) like every item.
    assert!(bare.abs() < 1e-3, "{bare}");
    // Asked again in the other order, the caches still keep them apart.
    assert!(x0(true, false).abs() < 1e-3);
    assert!(x0(true, true) > NUMBER_GAP_MM);
}

// ---------------------------------------------------------------- commands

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

/// The cutting area of the active document, as `document.state` says.
fn area_of(s: &mut Session) -> Rect {
    let state = run(s, "document.state", json!({}));
    let a = &state["cutting_area_mm"];
    let v = |k: &str| a[k].as_f64().unwrap();
    Rect::new(v("x0"), v("y0"), v("x1"), v("y1"))
}

/// The top-left of the page of object `id` on the mat.
fn page_top_left(s: &Session, id: u64) -> Point {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    o.transform.affine(o.local_bounds) * o.frame.origin()
}

/// The pattern of object `id`.
fn pattern_of(s: &Session, id: u64) -> TestPattern {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .test_pattern
        .clone()
        .expect("a test pattern")
}

/// The error text of a command that must fail.
fn refused(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params.clone(), Origin::User) {
        Ok(r) => panic!("{id} {params} must fail, gave {r}"),
        Err(e) => e.to_string(),
    }
}

/// Adds the default pattern (Quick check, full width) and returns its id.
fn add_quick(s: &mut Session) -> u64 {
    run(s, "tools.test_patterns", json!({}))["id"]
        .as_u64()
        .unwrap()
}

/// A plain square object, `side` mm, at the top-left of the SVG page.
fn add_square(s: &mut Session, side: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}mm" height="{side}mm" viewBox="0 0 {side} {side}"><rect x="0" y="0" width="{side}" height="{side}"/></svg>"#
    );
    run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "square" }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// What a refused command must leave as it was: the document as saved,
/// and every object's geometry.
fn doc_key(s: &Session) -> (Value, Vec<Vec<CutPath>>) {
    let doc = &s.doc().document;
    (
        serde_json::to_value(doc).unwrap(),
        doc.objects.iter().map(|o| (*o.geometry).clone()).collect(),
    )
}

/// The smallest size a refusal names: rounded up to 0.1 mm, so typing it
/// is accepted.
fn smallest_text(v: f64) -> String {
    format!("{:.1} mm", (v * 10.0).ceil() / 10.0)
}

#[test]
fn test_patterns_adds_one_quick_check_at_full_width() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let area = area_of(&mut s);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    let id = r["id"].as_u64().unwrap();
    assert!(r.get("svg_path").is_none());
    let doc = &s.doc().document;
    assert_eq!(doc.objects.len(), 1);
    let o = &doc.objects[0];
    assert_eq!(o.id.0, id);
    assert_eq!(o.name, "Test pattern");
    let p = o.test_pattern.clone().unwrap();
    assert_eq!(p.tests, quick());
    assert_eq!(p.size, PatternSize::Width(area.width()));
    assert_eq!(r["width_mm"].as_f64().unwrap(), area.width(), "{r}");
    assert_eq!(o.frame.width(), area.width());
    assert_eq!(r["height_mm"].as_f64().unwrap(), o.frame.height(), "{r}");
    let keys: Vec<&str> = quick().iter().map(|t| t.key()).collect();
    assert_eq!(r["tests"], json!(keys));
    let f = frontier(&p.tests, &p.ladder);
    assert_eq!(r["min_width_mm"].as_f64().unwrap(), f.min_width());
    assert_eq!(r["min_height_mm"].as_f64().unwrap(), f.min_height());
    // The page's top-left is the cutting area's top-left.
    let at = page_top_left(&s, id);
    assert!((at - area.origin()).hypot() < 1e-9, "{at:?} {area:?}");
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![id]
    );
    assert!(
        s.doc().document.notes.is_empty(),
        "the notes stay as they are"
    );
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.objects.is_empty());
}

#[test]
fn the_ladder_starts_from_the_material_force() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let doc = &s.doc().document;
    let plotter = s.profiles.plotter(&doc.job.plotter_id).unwrap();
    let material = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!(
        pattern_of(&s, id).ladder,
        Ladder::default_for(material.force, plotter.force_range)
    );
}

#[test]
fn test_patterns_takes_tests_and_a_height() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "circles"], "height_mm": 80 }),
    );
    let id = r["id"].as_u64().unwrap();
    let p = pattern_of(&s, id);
    assert_eq!(
        p.tests,
        BTreeSet::from([PatternTest::Peel, PatternTest::Circles])
    );
    assert_eq!(p.size, PatternSize::Height(80.0));
    assert_eq!(r["height_mm"].as_f64().unwrap(), 80.0, "{r}");
    let want = frontier(&p.tests, &p.ladder).for_height(80.0).page.x;
    assert_eq!(r["width_mm"].as_f64().unwrap(), want, "{r}");
    assert_eq!(r["tests"], json!(["peel", "circles"]));
    // tests wins over preset.
    let r = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "everything", "tests": ["mirror"] }),
    );
    assert_eq!(r["tests"], json!(["mirror"]));
}

#[test]
fn test_patterns_takes_a_preset() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    for (preset, want) in [
        ("quick_check", Preset::QuickCheck),
        ("everything", Preset::Everything),
        ("force_only", Preset::ForceOnly),
        ("peel_test", Preset::PeelTest),
    ] {
        let r = run(&mut s, "tools.test_patterns", json!({ "preset": preset }));
        let p = pattern_of(&s, r["id"].as_u64().unwrap());
        assert_eq!(p.tests, want.tests(true), "{preset}");
    }
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "preset": "round" }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "layout": "strip" }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    // The schema names the presets.
    let schema = registry::get("tools.test_patterns")
        .unwrap()
        .params_schema();
    let text = serde_json::to_string(&schema).unwrap();
    for word in [
        "quick_check",
        "everything",
        "force_only",
        "peel_test",
        "top_left",
        "free_spot",
    ] {
        assert!(text.contains(word), "{word}: {text}");
    }
}

#[test]
fn the_peel_test_preset_is_first_and_small() {
    assert_eq!(Preset::ALL[0], Preset::PeelTest);
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let v = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    );
    assert_eq!(v["tests"], json!(["peel"]));
    // 45 x 20 mm plus the 4 mm border on each side.
    assert!((v["width_mm"].as_f64().unwrap() - 53.0).abs() < 0.5, "{v}");
    assert!((v["height_mm"].as_f64().unwrap() - 28.0).abs() < 0.5, "{v}");
    assert_eq!(
        Preset::matching(&[PatternTest::Peel].into(), false),
        Some(Preset::PeelTest)
    );
    // Added at the top-left of the cutting area, as before.
    let area = area_of(&mut s);
    let at = page_top_left(&s, v["id"].as_u64().unwrap());
    assert!((at - area.origin()).hypot() < 1e-9, "{at:?} {area:?}");
}

#[test]
fn a_single_test_starts_on_its_lowest_page_not_its_narrowest() {
    let peel: BTreeSet<PatternTest> = [PatternTest::Peel].into();
    let f = frontier(&peel, &LADDER);
    // The narrowest page is the turned peel test, standing up.
    let narrow = f.for_width(f.min_width());
    assert!(narrow.page.y > narrow.page.x, "{:?}", narrow.page);
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let v = run(&mut s, "tools.test_patterns", json!({ "tests": ["peel"] }));
    let (w, h) = (
        v["width_mm"].as_f64().unwrap(),
        v["height_mm"].as_f64().unwrap(),
    );
    assert!(w > h, "a landscape page: {v}");
    assert!((h - f.min_height()).abs() < 1e-9, "{v}");
    let p = pattern_of(&s, v["id"].as_u64().unwrap());
    assert_eq!(p.size, PatternSize::Height(f.min_height()));
    // Two tests (both rulers too) still start at the area's width.
    let area = area_of(&mut s);
    let v = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["ruler_x", "ruler_y"] }),
    );
    assert_eq!(v["width_mm"].as_f64().unwrap(), area.width(), "{v}");
}

/// The page of the pattern object `id` on the mat.
fn page_rect(s: &Session, id: u64) -> Rect {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    Rect::from_origin_size(page_top_left(s, id), o.frame.size())
}

/// A square of `side` mm with its top-left at `at`.
fn square_at(s: &mut Session, side: f64, at: Point) -> u64 {
    let id = add_square(s, side);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": at.x, "y_mm": at.y }),
    );
    id
}

#[test]
fn free_spot_places_the_peel_test_away_from_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let area = area_of(&mut s);
    let square = square_at(&mut s, 100.0, area.origin());
    // Hidden objects count too: they may be shown and cut later.
    let hidden = square_at(&mut s, 30.0, Point::new(area.x0 + 110.0, area.y0));
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let v = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    );
    let id = v["id"].as_u64().unwrap();
    let page = page_rect(&s, id);
    assert!((page.width() - 53.0).abs() < 0.5 && (page.height() - 28.0).abs() < 0.5);
    for other in [square, hidden] {
        let o = s.doc().document.get(ObjectId(other)).unwrap();
        let b = bounds(&o.placed_paths()).unwrap().inflate(5.0, 5.0);
        let overlap = b.intersect(page);
        assert!(
            overlap.width() <= 1e-6 || overlap.height() <= 1e-6,
            "{page:?} overlaps {b:?}"
        );
    }
    assert!(
        page.x0 >= area.x0 - 1e-6
            && page.y0 >= area.y0 - 1e-6
            && page.x1 <= area.x1 + 1e-6
            && page.y1 <= area.y1 + 1e-6,
        "{page:?} {area:?}"
    );
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![id]
    );
    // One undo step takes it back.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.get(ObjectId(id)).is_none());
}

#[test]
fn no_room_for_the_peel_test_is_refused_with_its_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let area = area_of(&mut s);
    square_at(&mut s, area.width().min(area.height()), area.origin());
    let before = doc_key(&s);
    let out = tempfile::tempdir().unwrap();
    let svg = out.path().join("peel.svg");
    match s.execute(
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot", "svg_path": svg }),
        Origin::User,
    ) {
        Err(CommandError::Refused(text)) => assert_eq!(
            text,
            "There is no free spot for the peel test: it needs 53 x 28 mm with 5 mm around it. Move your design closer together, or pick a larger mat."
        ),
        other => panic!("{other:?}"),
    }
    assert!(doc_key(&s) == before, "a refusal changes nothing");
    assert!(!svg.exists(), "a refusal writes no file");
}

#[test]
fn place_needs_the_pattern_added() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let e = s
        .execute(
            "tools.test_patterns",
            json!({
                "preset": "peel_test",
                "place": "free_spot",
                "add_to_document": false,
                "svg_path": dir.path().join("p.svg"),
            }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
}

#[test]
fn setting_the_peel_test_preset_shrinks_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let area = area_of(&mut s);
    let id = add_quick(&mut s);
    assert_eq!(page_rect(&s, id).width(), area.width());
    let v = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "peel_test" }),
    );
    assert_eq!(v["tests"], json!(["peel"]));
    let page = page_rect(&s, id);
    assert!(
        (page.width() - 53.0).abs() < 0.5 && (page.height() - 28.0).abs() < 0.5,
        "{page:?}"
    );
    assert!(
        (page.origin() - area.origin()).hypot() < 1e-9,
        "keeps its top-left"
    );
    // A size given with it wins.
    let v = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "quick_check", "width_mm": 200.0 }),
    );
    assert_eq!(v["width_mm"].as_f64().unwrap(), 200.0);
    let v = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "peel_test", "width_mm": 100.0 }),
    );
    assert_eq!(v["width_mm"].as_f64().unwrap(), 100.0);
}

#[test]
fn the_peel_test_preset_with_more_tests_keeps_the_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let area = area_of(&mut s);
    let id = add_quick(&mut s);
    // One row of the peel test, the tips and both rulers would be wider
    // than the mat: the page keeps the area's width.
    let v = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "peel_test", "enable": ["tips", "ruler_x", "ruler_y"] }),
    );
    assert_eq!(v["tests"], json!(["peel", "ruler_x", "ruler_y", "tips"]));
    assert_eq!(pattern_of(&s, id).size, PatternSize::Width(area.width()));
    assert!(page_rect(&s, id).width() <= area.width() + 1e-9);
    // Enabled and disabled back to the peel test alone: the lowest page.
    let v = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "peel_test", "enable": ["tips"], "disable": ["tips"] }),
    );
    assert_eq!(v["tests"], json!(["peel"]));
    let page = page_rect(&s, id);
    assert!(
        (page.width() - 53.0).abs() < 0.5 && (page.height() - 28.0).abs() < 0.5,
        "{page:?}"
    );
}

#[test]
fn a_preset_after_the_peel_test_gets_the_size_of_a_fresh_one() {
    for preset in ["quick_check", "everything"] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(&dir);
        let area = area_of(&mut s);
        let fresh = run(&mut s, "tools.test_patterns", json!({ "preset": preset }));
        let fresh_id = fresh["id"].as_u64().unwrap();
        let fresh_size = pattern_of(&s, fresh_id).size;
        let fresh_page = page_rect(&s, fresh_id);
        let id = add_quick(&mut s);
        run(
            &mut s,
            "object.set_test_pattern",
            json!({ "id": id, "preset": "peel_test" }),
        );
        let v = run(
            &mut s,
            "object.set_test_pattern",
            json!({ "id": id, "preset": preset }),
        );
        assert_eq!(pattern_of(&s, id).size, fresh_size, "{preset}");
        assert_eq!(v["width_mm"], fresh["width_mm"], "{preset}");
        assert_eq!(v["height_mm"], fresh["height_mm"], "{preset}");
        let page = page_rect(&s, id);
        assert!(
            (page.width() - fresh_page.width()).abs() < 1e-9
                && (page.height() - fresh_page.height()).abs() < 1e-9,
            "{preset}: {page:?} {fresh_page:?}"
        );
        assert!(
            page.x0 >= area.x0 - 1e-9 && page.x1 <= area.x1 + 1e-9 && page.y1 <= area.y1 + 1e-9,
            "{preset} fits the mat: {page:?} {area:?}"
        );
    }
}

#[test]
fn a_test_switched_on_next_to_a_single_test_gets_the_area_width() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let area = area_of(&mut s);
    let id = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "enable": ["offset", "details", "mirror", "ruler_x", "tips"] }),
    );
    assert_eq!(pattern_of(&s, id).size, PatternSize::Width(area.width()));
    assert!(page_rect(&s, id).width() <= area.width() + 1e-9);
    // A size given with it wins.
    let id = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "quick_check", "width_mm": 200.0 }),
    );
    assert_eq!(pattern_of(&s, id).size, PatternSize::Width(200.0));
}

#[test]
fn width_and_height_together_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let both = json!({ "width_mm": 200, "height_mm": 100 });
    let e = refused(&mut s, "tools.test_patterns", both.clone());
    assert!(e.contains("width_mm") && e.contains("height_mm"), "{e}");
    assert!(s.doc().document.objects.is_empty());
    let id = add_quick(&mut s);
    let before = pattern_of(&s, id);
    let mut params = both;
    params["id"] = json!(id);
    let e = refused(&mut s, "object.set_test_pattern", params);
    assert!(e.contains("width_mm") && e.contains("height_mm"), "{e}");
    assert_eq!(pattern_of(&s, id), before);
    // At least one field.
    let e = refused(&mut s, "object.set_test_pattern", json!({ "id": id }));
    assert!(e.contains("at least one"), "{e}");
}

#[test]
fn an_unknown_test_key_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let e = refused(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "wobble"] }),
    );
    assert!(e.contains("wobble"), "{e}");
    for t in PatternTest::ALL {
        assert!(e.contains(t.key()), "{e} lists {}", t.key());
    }
    assert!(s.doc().document.objects.is_empty());
    let id = add_quick(&mut s);
    for field in ["enable", "disable"] {
        let e = refused(
            &mut s,
            "object.set_test_pattern",
            json!({ "id": id, field: ["wobble"] }),
        );
        assert!(e.contains("wobble") && e.contains("s_curve"), "{e}");
    }
    // An empty list is no pattern.
    let e = refused(&mut s, "tools.test_patterns", json!({ "tests": [] }));
    assert!(e.contains("at least one test"), "{e}");
}

#[test]
fn a_size_below_the_smallest_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let f = frontier(&quick(), &LADDER);
    let e = refused(&mut s, "tools.test_patterns", json!({ "width_mm": 50 }));
    assert!(e.contains(&smallest_text(f.min_width())), "{e}");
    let e = refused(&mut s, "tools.test_patterns", json!({ "height_mm": 5 }));
    assert!(e.contains(&smallest_text(f.min_height())), "{e}");
    assert!(s.doc().document.objects.is_empty());
    let id = add_quick(&mut s);
    let before = pattern_of(&s, id);
    let e = refused(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "width_mm": 50 }),
    );
    assert!(e.contains(&smallest_text(f.min_width())), "{e}");
    assert_eq!(pattern_of(&s, id), before);
    // The size the refusal names is accepted.
    let named = (f.min_width() * 10.0).ceil() / 10.0;
    let r = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "width_mm": named }),
    );
    assert_eq!(r["width_mm"].as_f64().unwrap(), named, "{r}");
    // A size that is no number of mm is refused too.
    for bad in [json!(0), json!(-10)] {
        refused(
            &mut s,
            "object.set_test_pattern",
            json!({ "id": id, "height_mm": bad }),
        );
    }
}

#[test]
fn a_default_width_below_the_smallest_is_held_at_the_smallest() {
    // A roll narrower than the smallest Quick check: the width was not set
    // on purpose, so it is not refused; the page is the smallest, and the
    // report says it does not fit.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 100.0);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    let min = frontier(&quick(), &LADDER).min_width();
    assert!(min > 90.0);
    assert_eq!(r["width_mm"].as_f64().unwrap(), min, "{r}");
}

#[test]
fn force_only_preset_includes_the_ladder() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "force_only" }),
    );
    assert_eq!(
        pattern_of(&s, id).tests,
        BTreeSet::from([PatternTest::Peel, PatternTest::ForceLadder])
    );
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "everything" }),
    );
    assert_eq!(
        pattern_of(&s, id).tests,
        PatternTest::ALL.into_iter().collect::<BTreeSet<_>>()
    );
    // The switch and the command take it too.
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "quick_check", "enable": ["force_ladder"] }),
    );
    assert!(pattern_of(&s, id).tests.contains(&PatternTest::ForceLadder));
    let r = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    );
    assert_eq!(r["tests"], json!(["peel", "force_ladder"]), "{r}");
}

#[test]
fn the_last_test_cannot_be_switched_off() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(&mut s, "tools.test_patterns", json!({ "tests": ["peel"] }));
    let id = r["id"].as_u64().unwrap();
    let before = pattern_of(&s, id);
    let e = refused(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "disable": ["peel"] }),
    );
    assert!(
        e.contains("A test pattern needs at least one test. Delete the object if you want none."),
        "{e}"
    );
    assert_eq!(pattern_of(&s, id), before);
}

#[test]
fn set_test_pattern_refuses_an_object_that_is_no_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_square(&mut s, 20.0);
    let e = refused(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "everything" }),
    );
    assert!(e.contains("not a test pattern"), "{e}");
}

#[test]
fn set_test_pattern_order_is_preset_enable_disable_ladder_size() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let r = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "everything", "disable": ["ruler_y"], "width_mm": 200 }),
    );
    let mut want = Preset::Everything.tests(true);
    want.remove(&PatternTest::RulerY);
    let p = pattern_of(&s, id);
    assert_eq!(p.tests, want);
    assert_eq!(p.size, PatternSize::Width(200.0));
    assert_eq!(r["width_mm"].as_f64().unwrap(), 200.0, "{r}");
    assert_eq!(r["id"].as_u64().unwrap(), id);
    // enable comes after the preset, disable after enable.
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "quick_check", "enable": ["circles", "s_curve"], "disable": ["s_curve"] }),
    );
    let mut want = quick();
    want.insert(PatternTest::Circles);
    assert_eq!(pattern_of(&s, id).tests, want);
    // The ladder is set too, and stays inside the plotter's forces.
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "ladder": { "start_force": 10, "step": 3, "count": 4 } }),
    );
    assert_eq!(
        pattern_of(&s, id).ladder,
        Ladder {
            start_force: 10,
            step: 3,
            count: 4
        }
    );
    // The size switches sides.
    let r = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "height_mm": 150 }),
    );
    assert_eq!(pattern_of(&s, id).size, PatternSize::Height(150.0));
    assert_eq!(r["height_mm"].as_f64().unwrap(), 150.0, "{r}");
}

#[test]
fn one_undo_puts_the_pattern_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    // Not at the area's corner, so the anchor is seen.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 12.5, "dy_mm": 30.0 }),
    );
    let snapshot = |s: &Session| {
        let o = s.doc().document.get(ObjectId(id)).unwrap();
        (
            o.test_pattern.clone().unwrap(),
            (*o.geometry).clone(),
            page_top_left(s, id),
        )
    };
    let first = snapshot(&s);
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "everything" }),
    );
    let second = snapshot(&s);
    assert_ne!(second.0, first.0);
    // The page keeps its top-left.
    assert!((second.2 - first.2).hypot() < 1e-9);
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "width_mm": 200 }),
    );
    assert!((snapshot(&s).2 - first.2).hypot() < 1e-9);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(snapshot(&s), second);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(snapshot(&s), first);
}

#[test]
fn ladder_values_are_checked_against_the_plotter() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let before = pattern_of(&s, id);
    let e = refused(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "ladder": { "start_force": 30, "step": 2, "count": 5 } }),
    );
    assert!(e.contains("38") && e.contains("33"), "{e}");
    for bad in [
        json!({ "start_force": 10, "step": 2, "count": 9 }),
        json!({ "start_force": 10, "step": 0, "count": 5 }),
        json!({ "start_force": 0, "step": 2, "count": 5 }),
    ] {
        refused(
            &mut s,
            "object.set_test_pattern",
            json!({ "id": id, "ladder": bad }),
        );
    }
    assert_eq!(pattern_of(&s, id), before);
}

#[test]
fn transform_commands_refuse_a_test_pattern() {
    use flatcraft_engine::commands::object::{PATTERN_IN_MIXED, PATTERN_LOCKED};
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let other = add_square(&mut s, 20.0);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [other], "dy_mm": 150 }),
    );
    let calls = |ids: Value| {
        [
            ("object.scale", json!({ "ids": ids, "factor": 2 })),
            ("object.scale", json!({ "ids": ids, "factor": 1 })),
            ("object.rotate", json!({ "ids": ids, "degrees": 90 })),
            ("object.rotate", json!({ "ids": ids, "angle_deg": 0 })),
            ("object.mirror", json!({ "ids": ids, "axis": "horizontal" })),
            ("object.circular_copies", json!({ "ids": ids, "count": 4 })),
            ("object.link", json!({ "ids": ids })),
        ]
    };
    let before = doc_key(&s);
    for (ids, reason) in [
        (json!([id]), PATTERN_LOCKED),
        (json!([id, other]), PATTERN_IN_MIXED),
        (json!([other, id]), PATTERN_IN_MIXED),
    ] {
        for (cmd, params) in calls(ids.clone()) {
            let e = s.execute(cmd, params.clone(), Origin::User).unwrap_err();
            assert!(matches!(e, CommandError::Refused(_)), "{cmd} {params}: {e}");
            assert!(e.to_string().contains(reason), "{cmd} {params}: {e}");
            assert_eq!(doc_key(&s), before, "{cmd} {params}");
        }
    }
    // A group holding the pattern, and the selection, count too.
    let g = run(&mut s, "object.group", json!({ "ids": [id, other] }))["group_id"]
        .as_u64()
        .unwrap();
    let e = refused(
        &mut s,
        "object.rotate",
        json!({ "ids": [g], "degrees": 90 }),
    );
    assert!(e.contains(PATTERN_IN_MIXED), "{e}");
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "object.select", json!({ "ids": [id] }));
    let e = refused(&mut s, "object.mirror", json!({ "axis": "vertical" }));
    assert!(e.contains(PATTERN_LOCKED), "{e}");
    // The texts are plain words.
    for t in [PATTERN_LOCKED, PATTERN_IN_MIXED] {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
    // Moving works.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "dx_mm": 1, "dy_mm": 1 }),
    );
}

#[test]
fn cut_mode_is_fixed_but_overcut_is_not() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let other = add_square(&mut s, 20.0);
    let before = doc_key(&s);
    for params in [
        json!({ "ids": [id], "mode": "merged_outline" }),
        json!({ "ids": [id], "strokes": "outline" }),
        json!({ "ids": [id], "auto_threshold_mm": 2 }),
        json!({ "ids": [other, id], "mode": "visible_outline", "overcut_mm": 1 }),
    ] {
        let e = refused(&mut s, "object.set_cut_options", params.clone());
        assert!(e.contains("All lines"), "{params}: {e}");
        assert_eq!(doc_key(&s), before, "{params}");
    }
    // What the pattern has already is no change.
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines", "strokes": "auto", "auto_threshold_mm": "blade" }),
    );
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "overcut_mm": 1 }),
    );
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.cut.overcut_mm, Some(1.0));
    assert_eq!(o.cut.mode, flatcraft_core::document::CutMode::AllLines);
}

#[test]
fn duplicate_makes_an_independent_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let r = run(&mut s, "object.duplicate", json!({ "ids": [id] }));
    let copy = r["ids"][0].as_u64().unwrap();
    assert_eq!(pattern_of(&s, copy), pattern_of(&s, id));
    assert_eq!(
        s.doc().document.get(ObjectId(copy)).unwrap().link_group,
        None
    );
    let original = s.doc().document.get(ObjectId(id)).unwrap().clone();
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": copy, "preset": "everything" }),
    );
    let now = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(now.test_pattern, original.test_pattern);
    assert_eq!(*now.geometry, *original.geometry);
    assert_eq!(pattern_of(&s, copy).tests, Preset::Everything.tests(true));
    // object.copies without linked makes independent copies too.
    let r = run(&mut s, "object.copies", json!({ "id": id, "count": 1 }));
    let copy = r["ids"][0].as_u64().unwrap();
    assert_eq!(
        s.doc().document.get(ObjectId(copy)).unwrap().link_group,
        None
    );
    assert_eq!(pattern_of(&s, copy), pattern_of(&s, id));
}

#[test]
fn linked_copies_of_a_pattern_are_refused() {
    use flatcraft_engine::commands::object::PATTERN_LOCKED;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let before = doc_key(&s);
    for (cmd, params) in [
        (
            "object.copies",
            json!({ "id": id, "count": 2, "linked": true }),
        ),
        (
            "object.circular_copies",
            json!({ "ids": [id], "count": 3, "linked": true }),
        ),
    ] {
        let e = refused(&mut s, cmd, params);
        assert!(e.contains(PATTERN_LOCKED), "{cmd}: {e}");
        assert_eq!(doc_key(&s), before, "{cmd}");
    }
    // object.duplicate has no linked copies at all: a copy of an object
    // that is no linked copy is independent, so linked is no field there.
    let e = s
        .execute(
            "object.duplicate",
            json!({ "ids": [id], "linked": true }),
            Origin::User,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::InvalidParams(_)), "{e}");
    assert_eq!(doc_key(&s), before);
}

#[test]
fn file_commands_refuse_a_test_pattern() {
    use flatcraft_engine::commands::object::PATTERN_NO_FILE;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let other = add_square(&mut s, 20.0);
    let file = dir.path().join("other.svg");
    std::fs::write(
        &file,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="20" height="20"/></svg>"#,
    )
    .unwrap();
    let before = doc_key(&s);
    let e = refused(&mut s, "object.relink", json!({ "id": id, "path": file }));
    assert!(e.contains(PATTERN_NO_FILE), "{e}");
    assert_eq!(doc_key(&s), before);
    // Only traced images are retraced.
    let e = refused(
        &mut s,
        "object.retrace",
        json!({ "id": id, "settings": {} }),
    );
    assert!(e.contains("not a raster image"), "{e}");
    assert_eq!(doc_key(&s), before);
    // A pattern with a link (a hand-edited file) is never reloaded.
    run(
        &mut s,
        "object.relink",
        json!({ "id": other, "path": file }),
    );
    s.doc_mut().document.get_mut(ObjectId(id)).unwrap().link =
        s.doc().document.get(ObjectId(other)).unwrap().link.clone();
    let before = doc_key(&s);
    let e = refused(&mut s, "object.reload", json!({ "ids": [id] }));
    assert!(e.contains(PATTERN_NO_FILE), "{e}");
    assert_eq!(doc_key(&s), before);
    // Reloading every linked object passes it by.
    let r = run(&mut s, "object.reload", json!({}));
    assert!(!r.to_string().contains(&format!("\"id\":{id}")), "{r}");
    for list in ["reloaded", "unchanged", "missing", "failed"] {
        assert!(
            !r[list].as_array().unwrap().contains(&json!(id)),
            "{list}: {r}"
        );
    }
    assert_eq!(doc_key(&s).1, before.1);
    assert!(!PATTERN_NO_FILE.contains('\u{2014}'));
}

#[test]
fn linked_copies_of_a_group_with_a_pattern_are_refused() {
    use flatcraft_engine::commands::object::PATTERN_NO_LINKED_COPIES;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let other = add_square(&mut s, 20.0);
    let g = run(&mut s, "object.group", json!({ "ids": [id, other] }))["group_id"]
        .as_u64()
        .unwrap();
    let before = doc_key(&s);
    let e = refused(
        &mut s,
        "object.copies",
        json!({ "id": g, "count": 1, "linked": true }),
    );
    assert!(e.contains(PATTERN_NO_LINKED_COPIES), "{e}");
    assert_eq!(doc_key(&s), before);
    assert!(!PATTERN_NO_LINKED_COPIES.contains('\u{2014}'));
}

#[test]
fn a_set_test_pattern_that_changes_nothing_makes_no_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let before = doc_key(&s);
    let r = run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "quick_check" }),
    );
    assert_eq!(r["width_mm"], json!(pattern_width(&s, id)), "{r}");
    assert_eq!(doc_key(&s), before);
    // One undo takes the pattern away: no step was added.
    run(&mut s, "edit.undo", json!({}));
    assert!(s.doc().document.objects.is_empty());
}

fn pattern_width(s: &Session, id: u64) -> f64 {
    s.doc().document.get(ObjectId(id)).unwrap().frame.width()
}

#[test]
fn document_state_lists_the_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(&mut s, "tools.test_patterns", json!({ "width_mm": 250 }));
    let state = run(&mut s, "document.state", json!({}));
    let o = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == r["id"])
        .unwrap();
    assert_eq!(o["kind"], "test_pattern");
    assert_eq!(o["test_pattern"]["size"], json!({ "width_mm": 250.0 }));
    assert_eq!(o["test_pattern"]["width_mm"], r["width_mm"]);
    assert_eq!(o["test_pattern"]["height_mm"], r["height_mm"]);
    assert_eq!(o["test_pattern"]["min_width_mm"], r["min_width_mm"]);
    assert_eq!(o["test_pattern"]["tests"], r["tests"]);
}

#[test]
fn test_patterns_writes_no_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let prefs = s.prefs.clone();
    let id = add_quick(&mut s);
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "preset": "everything" }),
    );
    assert_eq!(s.prefs, prefs);
}

#[test]
fn without_a_mat_the_pattern_follows_the_cutting_area() {
    // The preset roll without a mat: the pattern is as wide as its cutting
    // area.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(state["mat"]["kind"], "roll");
    let width = area_of(&mut s).width();
    let r = run(&mut s, "tools.test_patterns", json!({}));
    assert_eq!(r["width_mm"].as_f64().unwrap(), width, "{r}");
    // A wider roll, a wider pattern.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 500.0);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    assert_eq!(r["width_mm"].as_f64().unwrap(), 490.0, "{r}");
    // A narrow roll (cutting area 140 mm): the pattern fits it, never
    // narrower than its widest test.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 150.0);
    let r = run(&mut s, "tools.test_patterns", json!({}));
    let min = frontier(&quick(), &LADDER).min_width();
    assert!(min <= 140.0, "{min}");
    assert_eq!(r["width_mm"].as_f64().unwrap(), 140.0, "{r}");
}

#[test]
fn a_pattern_wider_than_a_narrow_roll_says_why_and_is_not_scaled() {
    // Below the Quick check's smallest width (the ruler across), the
    // pattern keeps its size, and the refusal says why instead of
    // offering to scale the tests or to fit a width it cannot reach.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 100.0);
    // As Layout has it: at the origin the whole job gets one issue.
    run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
    let r = run(&mut s, "tools.test_patterns", json!({}));
    assert!(
        r["min_width_mm"].as_f64().unwrap() > area_of(&mut s).width(),
        "{r}"
    );
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], false, "{r}");
    let issue = r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "larger_than_area")
        .unwrap_or_else(|| panic!("{r}"));
    assert_eq!(issue["hint"], flatcraft_engine::report::PATTERN_LARGER_HINT);
    assert!(issue["fixes"].as_array().unwrap().is_empty(), "{issue}");
}

#[test]
fn a_pattern_leaves_the_project_notes_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(
        &mut s,
        "document.append_notes",
        json!({ "text": "Blue vinyl, shiny side up." }),
    );
    let before = s.doc().document.notes.clone();
    run(&mut s, "tools.test_patterns", json!({}));
    assert_eq!(s.doc().document.notes, before);
}

#[test]
fn the_description_names_presets_sizes_and_refusals() {
    let description = registry::get("tools.test_patterns").unwrap().description();
    for word in [
        "quick_check",
        "everything",
        "force_only",
        "peel_test",
        "free_spot",
        "width_mm",
        "height_mm",
        "All lines",
        "object.set_test_pattern",
        "Force ladder",
    ] {
        assert!(description.contains(word), "{word}: {description}");
    }
    let set = registry::get("object.set_test_pattern").unwrap();
    assert!(set.mutates_document());
    for d in [description, set.description()] {
        assert!(!d.contains('\u{2014}'), "{d}");
    }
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
    assert!(!patterns::GuideSetting::FcValue.in_material());
    use patterns::GuideSetting as G;
    assert!(G::Force.in_material() && G::Speed.in_material() && G::Overcut.in_material());
    assert!(!G::BladeOffset.in_material() && !G::Scale.in_material());
}

#[test]
fn the_overcut_pair_is_one_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let r = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "everything" }),
    );
    let id = r["id"].as_u64().unwrap();
    let doc = &s.doc().document;
    // No second object for the square without overcut, and no group: the
    // job cuts that square without overcut inside the one object.
    assert_eq!(doc.objects.len(), 1);
    assert!(doc.groups.is_empty());
    let o = &doc.objects[0];
    assert_eq!(o.id.0, id);
    assert_eq!(o.cut.overcut_mm, None);
    for label in ["7-overcut-0", "7-overcut-material"] {
        assert!(!labelled(&o.geometry, label).is_empty(), "{label}");
    }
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
    let description = registry::get("tools.test_patterns").unwrap().description();
    assert!(description.contains("mirrored"), "{description}");
}

#[test]
fn the_peel_test_pattern_holds_the_peel_test() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    );
    let o = &s.doc().document.objects[0];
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
    // It is the sheet's test 1, and nothing else.
    assert_eq!(
        patterns::sheet_tests(o.geometry.iter()),
        BTreeSet::from([1])
    );
}

/// The Peel test's lowest page: 53 x 28 mm, landscape, the page a Peel
/// test pattern is added on (the window measures its room with it).
#[test]
fn the_peel_page_is_the_lowest_landscape_page() {
    let page = patterns::peel_page();
    assert!((page.x - 53.0).abs() < 1e-6, "{page:?}");
    assert!((page.y - 28.0).abs() < 1e-6, "{page:?}");
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let v = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    );
    assert_eq!(v["width_mm"].as_f64().unwrap(), page.x, "{v}");
    assert_eq!(v["height_mm"].as_f64().unwrap(), page.y, "{v}");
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
    // The Quick check as wide as the cutting area.
    let area = area_of(&mut s);
    assert_eq!(r["width_mm"].as_f64().unwrap(), area.width(), "{r}");
    let want = TestPattern {
        tests: quick(),
        size: PatternSize::Width(area.width()),
        ladder: LADDER,
    };
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        pattern_svg(&want).0
    );
    assert!(s.doc().document.objects.is_empty());
    // Only a file was written: the document is unchanged.
    assert!(!s.doc().undo.can_undo());
    assert!(!s.doc().dirty);
    let leftovers: Vec<_> = std::fs::read_dir(out.path()).unwrap().collect();
    assert_eq!(leftovers.len(), 1, "no temp file is left");
}

#[test]
fn agent_svg_path_in_config_dir_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let path = dir.path().join("sheet.svg");
    let e = s
        .execute(
            "tools.test_patterns",
            json!({ "preset": "everything", "width_mm": 280, "add_to_document": false, "svg_path": path }),
            Origin::Agent,
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::Refused(_)), "{e}");
    assert!(!path.exists());
    // The person may.
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "everything", "width_mm": 280, "add_to_document": false, "svg_path": path }),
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
fn a_sized_pattern_as_a_file_needs_no_cutting_area() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    // The plotter is gone: there is no cutting area.
    s.doc_mut().document.job.plotter_id = "gone".into();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("sheet.svg");
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "everything", "width_mm": 280, "add_to_document": false, "svg_path": path }),
    );
    let want = TestPattern {
        tests: Preset::Everything.tests(true),
        size: PatternSize::Width(280.0),
        ladder: LADDER,
    };
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        pattern_svg(&want).0
    );
    // Without a size the pattern takes the cutting width, so it needs one.
    assert!(
        s.execute(
            "tools.test_patterns",
            json!({ "add_to_document": false, "svg_path": path }),
            Origin::User,
        )
        .is_err()
    );
}

/// The page of object `id` on the mat.
fn page_of(s: &Session, id: u64) -> Rect {
    flatcraft_engine::commands::placed_frame(s.doc().document.get(ObjectId(id)).unwrap()).unwrap()
}

#[test]
fn an_anchor_keeps_that_corner_of_the_page() {
    // The canvas's left and top handles keep the opposite side: the right
    // edge for a width, the bottom edge for a height. One undo step each.
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let id = add_quick(&mut s);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
    let before = page_of(&s, id);
    let undo = s.doc().undo.undo_len();
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "width_mm": 200, "anchor": "top_right" }),
    );
    let after = page_of(&s, id);
    assert!(near(after.width(), 200.0), "{after:?}");
    assert!(near(after.x1, before.x1), "{before:?} {after:?}");
    assert!(near(after.y0, before.y0), "{before:?} {after:?}");
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let before = after;
    let h = before.height() + 30.0;
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "height_mm": h, "anchor": "bottom_left" }),
    );
    let after = page_of(&s, id);
    assert!(near(after.height(), h), "{after:?}");
    assert!(near(after.y1, before.y1), "{before:?} {after:?}");
    assert!(near(after.x0, before.x0), "{before:?} {after:?}");
    // Without one, the top-left stays.
    let before = after;
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "width_mm": 250 }),
    );
    let after = page_of(&s, id);
    assert!(near(after.x0, before.x0) && near(after.y0, before.y0));
    // An anchor alone changes nothing and is refused like an empty call.
    refused(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "anchor": "top_right" }),
    );
}

/// The `thin_slivers` issues of `document.check` and of `job.preview`.
fn thin_slivers(s: &mut Session) -> Vec<Value> {
    let mut found = Vec::new();
    for command in ["document.check", "job.preview"] {
        let r = run(s, command, json!({}));
        found.extend(
            r["issues"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i["code"] == "thin_slivers")
                .cloned(),
        );
    }
    found
}

/// The test pattern is thin on purpose (the frame of the small details
/// finds the blade's limit), so it gets no thin strip warning.
#[test]
fn a_test_pattern_has_no_thin_strip_warning() {
    for params in [json!({}), json!({ "preset": "everything" })] {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session(&dir);
        run(&mut s, "tools.test_patterns", params.clone());
        let found = thin_slivers(&mut s);
        assert!(found.is_empty(), "{params}: {found:?}");
    }
}

/// FlatCraft steers the blade: the blade offset helps, up or down. The
/// plotter corrects the corners itself: only the FC value does, and nobody
/// knows yet which way.
#[test]
fn the_advice_fits_who_corrects_the_corners() {
    use patterns::GuideSetting as G;
    let dir = tempfile::tempdir().unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    let on = |id: &str| profiles.plotter(id).unwrap();
    let test = |n: u8| patterns::GUIDE.iter().find(|t| t.number == n).unwrap();
    let texts = |n: u8, p: Option<&flatcraft_device::PlotterProfile>| -> Vec<(String, G)> {
        let lines = test(n).lines_on(p, Tool::Blade);
        lines
            .iter()
            .map(|l| (format!("{}: {}.", l.seen, l.fix), l.setting))
            .collect()
    };
    let jinka = on("jinka-xl-pro-721");
    for p in [Some(&jinka), None] {
        for (n, fixes) in [(2, 3), (6, 1)] {
            let lines = texts(n, p);
            assert_eq!(lines.len(), test(n).lines.len());
            let offset = lines.iter().filter(|(_, s)| *s == G::BladeOffset);
            assert_eq!(offset.count(), fixes, "test {n}");
            assert!(lines.iter().all(|(_, s)| *s != G::FcValue));
        }
    }
    // A wrong offset shows on small circles too.
    let circle = "The start and the end of a circle do not meet";
    assert!(
        texts(2, Some(&jinka))
            .iter()
            .any(|(t, _)| t.contains(circle))
    );

    let cameo = on("silhouette-cameo-2");
    for n in [2, 6] {
        let lines = texts(n, Some(&cameo));
        assert!(lines.iter().all(|(_, s)| *s != G::BladeOffset));
        let fc: Vec<_> = lines.iter().filter(|(_, s)| *s == G::FcValue).collect();
        let [(text, _)] = fc[..] else {
            panic!("test {n}: one line about the FC value: {fc:?}")
        };
        assert!(text.contains("the blade offset changes nothing here"));
        assert!(text.contains("change the FC value in its preset a little and cut the test again"));
        for direction in ["raise", "lower", "higher", "smaller", "bigger"] {
            assert!(!text.contains(direction), "{text}");
        }
    }
    assert!(
        texts(2, Some(&cameo))[0]
            .0
            .contains("a small circle do not meet")
    );
    // The other tests read the same on both.
    for t in patterns::GUIDE
        .iter()
        .filter(|t| ![2, 6].contains(&t.number))
    {
        assert_eq!(texts(t.number, Some(&cameo)), texts(t.number, None));
    }
}

/// The FC line comes once, wherever the lines about the offset stand.
#[test]
fn the_fc_line_does_not_depend_on_the_order() {
    use patterns::{GuideLine, GuideSetting as G, GuideTest};
    const fn line(setting: G) -> GuideLine {
        let (seen, fix) = ("You see it", "change it");
        GuideLine { seen, fix, setting }
    }
    const LINES: &[GuideLine] = &[
        line(G::Overcut),
        line(G::BladeOffset),
        line(G::Speed),
        line(G::BladeOffset),
    ];
    let dir = tempfile::tempdir().unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    let cameo = profiles.plotter("silhouette-cameo-2").unwrap();
    let test = GuideTest {
        lines: LINES,
        ..*patterns::GUIDE.iter().find(|t| t.number == 2).unwrap()
    };
    let lines = test.lines_on(Some(&cameo), Tool::Blade);
    let settings: Vec<G> = lines.iter().map(|l| l.setting).collect();
    assert_eq!(settings, [G::Overcut, G::FcValue, G::Speed]);
}

/// Without knife compensation nobody uses the blade offset: the advice
/// leads to Knife compensation.
#[test]
fn without_knife_compensation_the_advice_leads_there() {
    use patterns::GuideSetting as G;
    let dir = tempfile::tempdir().unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    let mut plotter = profiles.plotter("jinka-xl-pro-721").unwrap();
    plotter.knife_compensation = flatcraft_device::KnifeCompensation::None;
    for n in [2, 6] {
        let test = patterns::GUIDE.iter().find(|t| t.number == n).unwrap();
        assert_eq!(test.note_on(Some(&plotter), Tool::Blade), None);
        let lines = test.lines_on(Some(&plotter), Tool::Blade);
        let of = |s: G| lines.iter().filter(move |l| l.setting == s);
        assert_eq!((of(G::BladeOffset).count(), of(G::FcValue).count()), (0, 0));
        assert_eq!(of(G::KnifeCompensation).count(), 1, "test {n}");
        let fix = of(G::KnifeCompensation).next().unwrap().fix;
        assert!(fix.contains("FlatCraft does not steer the blade"), "{fix}");
        assert!(fix.contains("the blade offset changes nothing"), "{fix}");
        assert!(fix.contains("Knife compensation in its preset"), "{fix}");
        assert!(
            fix.contains("who corrects the corners, FlatCraft or the plotter"),
            "{fix}"
        );
    }
}

/// An export only holds the shapes: no value of its preset steers a blade.
#[test]
fn an_export_gets_no_advice_on_the_offset() {
    use patterns::GuideSetting as G;
    let dir = tempfile::tempdir().unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    let export = profiles.plotter("cricut-design-space-svg").unwrap();
    for n in [2, 6] {
        let test = patterns::GUIDE.iter().find(|t| t.number == n).unwrap();
        let lines = test.lines_on(Some(&export), Tool::Blade);
        assert_eq!(lines.len(), 1, "test {n}");
        assert!([G::Overcut, G::Speed].contains(&lines[0].setting));
        let note = test.note_on(Some(&export), Tool::Blade).unwrap();
        assert!(note.contains("the app of your cutter"), "{note}");
    }
}

/// A pen has no offset: its step hears that the test is for a blade.
#[test]
fn a_pen_step_gets_no_advice_on_a_blade() {
    let dir = tempfile::tempdir().unwrap();
    let profiles = ProfileStore::load(dir.path()).unwrap();
    for id in ["jinka-xl-pro-721", "silhouette-cameo-2"] {
        let plotter = profiles.plotter(id).unwrap();
        for test in &patterns::GUIDE {
            let lines = test.lines_on(Some(&plotter), Tool::Pen);
            let note = test.note_on(Some(&plotter), Tool::Pen);
            assert_eq!(test.note_on(Some(&plotter), Tool::Blade), None);
            if [2, 6].contains(&test.number) {
                assert!(lines.is_empty(), "{id} {}", test.number);
                assert!(note.unwrap().contains("This test is for a blade"));
            } else {
                assert_eq!(lines.len(), test.lines.len());
                assert_eq!(note, None);
            }
        }
    }
}
