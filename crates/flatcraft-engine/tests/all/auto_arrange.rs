//! Arrange once (`arrange.auto`): packing the selection around the
//! objects placed by hand.

use flatcraft_core::document::ObjectId;
use flatcraft_core::geometry::bounds;
use flatcraft_device::ProfileStore;
use flatcraft_engine::placement::{self, AutoObject};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use kurbo::{Point, Rect, Vec2};
use proptest::prelude::*;
use serde_json::{Value, json};

/// The cutting area of the default (uncalibrated) Cameo 2 mat.
const AREA: Rect = Rect::new(5.0, 5.0, 299.8, 299.8);

/// How much closer than the spacing still counts as the spacing (float
/// noise of usvg's f32 import and of the moves).
const TOL: f64 = 1e-4;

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

/// A `w` x `h` mm rectangle, moved so its box starts at `at`.
fn rect_at(s: &mut Session, w: f64, h: f64, at: Point) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400mm" height="400mm" viewBox="0 0 400 400"><rect x="0" y="0" width="{w}" height="{h}"/></svg>"#
    );
    let id = run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "rect" }),
    )["id"]
        .as_u64()
        .unwrap();
    let b = boxed(s, id);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": at.x - b.x0, "dy_mm": at.y - b.y0 }),
    );
    id
}

fn boxed(s: &Session, id: u64) -> Rect {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    bounds(&o.placed_paths())
        .or_else(|| flatcraft_engine::commands::placed_frame(o))
        .unwrap()
}

/// A blank 300 x 300 px picture (about 25.4 mm at 300 dpi): it traces to
/// nothing, so it has no cut geometry, only its image. Its box starts at `at`.
fn blank_picture(s: &mut Session, dir: &tempfile::TempDir, at: Point) -> u64 {
    let path = dir.path().join("blank.png");
    image::GrayImage::from_pixel(300, 300, image::Luma([255]))
        .save(&path)
        .unwrap();
    let id = run(s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert!(
        o.placed_paths().is_empty(),
        "the blank picture traced to something"
    );
    let b = boxed(s, id);
    assert!(b.width() > 20.0 && b.height() > 20.0, "{b:?}");
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": at.x - b.x0, "dy_mm": at.y - b.y0 }),
    );
    id
}

fn ids(v: &Value) -> Vec<u64> {
    let mut out: Vec<u64> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_u64().unwrap())
        .collect();
    out.sort_unstable();
    out
}

/// The gap between two boxes: the larger of the gaps along x and y (0 or
/// less when they overlap).
fn gap(a: Rect, b: Rect) -> f64 {
    let gx = (b.x0 - a.x1).max(a.x0 - b.x1);
    let gy = (b.y0 - a.y1).max(a.y0 - b.y1);
    gx.max(gy)
}

fn within(r: Rect, area: Rect) -> bool {
    r.x0 >= area.x0 - TOL && r.y0 >= area.y0 - TOL && r.x1 <= area.x1 + TOL && r.y1 <= area.y1 + TOL
}

/// Three objects to pack, two placed by hand in the middle of the mat.
struct Scene {
    packed: Vec<u64>,
    fixed: Vec<u64>,
}

fn scene(s: &mut Session) -> Scene {
    let fixed = vec![
        rect_at(s, 60.0, 40.0, Point::new(20.0, 20.0)),
        rect_at(s, 80.0, 50.0, Point::new(120.0, 100.0)),
    ];
    let packed = vec![
        rect_at(s, 50.0, 30.0, Point::new(200.0, 220.0)),
        rect_at(s, 40.0, 60.0, Point::new(30.0, 200.0)),
        rect_at(s, 70.0, 20.0, Point::new(150.0, 250.0)),
    ];
    Scene { packed, fixed }
}

#[test]
fn the_selection_is_packed_around_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let sc = scene(&mut s);
    let fixed_before: Vec<Rect> = sc.fixed.iter().map(|&i| boxed(&s, i)).collect();
    run(&mut s, "object.select", json!({ "ids": sc.packed }));
    let r = run(&mut s, "arrange.auto", json!({ "spacing_mm": 5.0 }));
    assert_eq!(ids(&r["placed"]), sc.packed, "{r}");
    assert!(ids(&r["did_not_fit"]).is_empty(), "{r}");
    assert_eq!(ids(&r["fixed"]), sc.fixed, "{r}");
    // The others did not move at all.
    for (&i, b) in sc.fixed.iter().zip(&fixed_before) {
        assert_eq!(boxed(&s, i), *b);
    }
    let packed: Vec<Rect> = sc.packed.iter().map(|&i| boxed(&s, i)).collect();
    for (k, a) in packed.iter().enumerate() {
        assert!(within(*a, AREA), "{a:?}");
        for f in &fixed_before {
            assert!(gap(*a, *f) >= 5.0 - TOL, "{a:?} near {f:?}");
        }
        for b in &packed[k + 1..] {
            assert!(gap(*a, *b) >= 5.0 - TOL, "{a:?} near {b:?}");
        }
    }
    // The tallest goes first, at the top-left: the fixed box at 20,20
    // leaves room only to its right (x 85).
    let tallest = boxed(&s, sc.packed[1]);
    assert!((tallest.x0 - 85.0).abs() < TOL, "{tallest:?}");
    assert!((tallest.y0 - 5.0).abs() < TOL, "{tallest:?}");
}

#[test]
fn nothing_selected_packs_every_visible_object() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let sc = scene(&mut s);
    let hidden = rect_at(&mut s, 20.0, 20.0, Point::new(250.0, 20.0));
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let hidden_before = boxed(&s, hidden);
    run(&mut s, "object.select", json!({ "ids": [] }));
    let r = run(&mut s, "arrange.auto", json!({}));
    let mut all = sc.packed.clone();
    all.extend(&sc.fixed);
    all.sort_unstable();
    assert_eq!(ids(&r["placed"]), all, "{r}");
    assert!(ids(&r["fixed"]).is_empty(), "{r}");
    // Hidden objects are neither packed nor packed around.
    assert_eq!(boxed(&s, hidden), hidden_before);
    // Tallest first at the top-left of the cutting area, as before.
    let first = boxed(&s, sc.packed[1]);
    assert!((first.x0 - AREA.x0).abs() < TOL && (first.y0 - AREA.y0).abs() < TOL);
}

#[test]
fn ids_win_over_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let sc = scene(&mut s);
    // The selection says the fixed ones; ids say only the first packed one.
    run(&mut s, "object.select", json!({ "ids": sc.fixed }));
    let others: Vec<(u64, Rect)> = sc
        .packed
        .iter()
        .chain(&sc.fixed)
        .skip(1)
        .map(|&i| (i, boxed(&s, i)))
        .collect();
    let r = run(&mut s, "arrange.auto", json!({ "ids": [sc.packed[0]] }));
    assert_eq!(ids(&r["placed"]), vec![sc.packed[0]], "{r}");
    assert_eq!(ids(&r["fixed"]).len(), 4, "{r}");
    for (i, b) in others {
        assert_eq!(boxed(&s, i), b, "object {i} moved");
    }
    let a = boxed(&s, sc.packed[0]);
    assert!((a.y0 - AREA.y0).abs() < TOL, "{a:?}");
    // An unknown id is refused.
    let e = s
        .execute("arrange.auto", json!({ "ids": [9999] }), Origin::User)
        .unwrap_err();
    assert!(e.to_string().contains("9999"), "{e}");
}

#[test]
fn objects_that_do_not_fit_around_the_others_stay() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    // One big object placed by hand leaves a 40 mm strip at the bottom.
    let wall = rect_at(&mut s, 294.8, 250.0, Point::new(5.0, 5.0));
    let small = rect_at(&mut s, 50.0, 30.0, Point::new(300.0, 300.0));
    let tall = rect_at(&mut s, 50.0, 60.0, Point::new(320.0, 10.0));
    let tall_before = boxed(&s, tall);
    run(&mut s, "object.select", json!({ "ids": [small, tall] }));
    let r = run(&mut s, "arrange.auto", json!({ "spacing_mm": 5.0 }));
    assert_eq!(ids(&r["placed"]), vec![small], "{r}");
    assert_eq!(ids(&r["did_not_fit"]), vec![tall], "{r}");
    assert_eq!(ids(&r["fixed"]), vec![wall], "{r}");
    assert_eq!(boxed(&s, tall), tall_before, "it keeps its place");
    let b = boxed(&s, small);
    assert!(
        (b.y0 - 260.0).abs() < TOL && (b.x0 - 5.0).abs() < TOL,
        "{b:?}"
    );
}

#[test]
fn one_undo_step_and_the_same_result_every_time() {
    let dir = tempfile::tempdir().unwrap();
    let mut results = Vec::new();
    for _ in 0..2 {
        let mut s = session(&dir);
        let sc = scene(&mut s);
        run(&mut s, "object.select", json!({ "ids": sc.packed }));
        let before: Vec<Rect> = sc.packed.iter().map(|&i| boxed(&s, i)).collect();
        let undo = s.doc().undo.undo_len();
        run(&mut s, "arrange.auto", json!({}));
        assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
        let after: Vec<Rect> = sc.packed.iter().map(|&i| boxed(&s, i)).collect();
        results.push(after.clone());
        run(&mut s, "edit.undo", json!({}));
        let back: Vec<Rect> = sc.packed.iter().map(|&i| boxed(&s, i)).collect();
        assert_eq!(back, before, "undo puts every object back");
    }
    // A fresh session with the same input: the same spots.
    assert_eq!(results[0], results[1]);
}

#[test]
fn lines_with_no_height_and_no_spacing_do_not_land_on_each_other() {
    let items: Vec<(u32, Rect)> = (0..3)
        .map(|k| (k, Rect::new(0.0, 50.0, 150.0, 50.0)))
        .collect();
    let (moves, missed) = placement::pack_around(&items, &[], AREA, 0.0);
    assert!(missed.is_empty());
    let placed: Vec<Rect> = moves
        .iter()
        .map(|(k, d)| items[*k as usize].1 + *d)
        .collect();
    for (k, a) in placed.iter().enumerate() {
        assert!(within(*a, AREA), "{a:?}");
        for b in &placed[k + 1..] {
            assert!(
                a.intersect(*b).width() <= 0.0 || a.y0 != b.y0,
                "{a:?} on {b:?}"
            );
        }
    }
    // A line as an obstacle is kept clear of too.
    let wall = Rect::new(5.0, 100.0, 299.8, 100.0);
    let item = [(0u32, Rect::new(0.0, 0.0, 50.0, 150.0))];
    let (moves, _) = placement::pack_around(&item, &[wall], AREA, 0.0);
    let b = item[0].1 + moves[0].1;
    assert!(b.y0 >= 100.0, "{b:?} crosses the line");
}

/// A box from random numbers, inside a 400 mm square around the mat.
fn any_box() -> impl Strategy<Value = Rect> {
    (
        -50.0..350.0f64,
        -50.0..350.0f64,
        0.0..120.0f64,
        0.0..120.0f64,
    )
        .prop_map(|(x, y, w, h)| Rect::new(x, y, x + w, y + h))
}

/// The seed of every property run in CI, as `CI_SEED` in
/// flatcraft-path's `tests/support/shapes.rs`: CI draws the same cases on
/// every run and every OS, so a red run is real and repeats. A failure
/// still writes its `cc` line to the `proptest-regressions` file, which
/// replays first.
const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

/// The proptest settings of a CI property run of `cases` cases.
fn ci_config(cases: u32) -> proptest::test_runner::Config {
    proptest::test_runner::Config {
        cases,
        rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
        ..proptest::test_runner::Config::default()
    }
}

proptest! {
    #![proptest_config(ci_config(200))]

    /// Every packed box lies inside the cutting area and keeps the spacing
    /// from every obstacle and every other packed box; the same input
    /// always gives the same result; every item is placed or missed.
    #[test]
    fn packed_boxes_keep_the_spacing_from_obstacles(
        obstacles in prop::collection::vec(any_box(), 0..8),
        items in prop::collection::vec(any_box(), 1..12),
        spacing in prop_oneof![Just(0.0), 0.0..20.0f64],
    ) {
        let keyed: Vec<(usize, Rect)> = items.iter().copied().enumerate().collect();
        let (moves, missed) = placement::pack_around(&keyed, &obstacles, AREA, spacing);
        prop_assert_eq!(moves.len() + missed.len(), items.len());
        let placed: Vec<Rect> = moves.iter().map(|(k, d)| items[*k] + *d).collect();
        for (k, a) in placed.iter().enumerate() {
            prop_assert!(within(*a, AREA), "{:?} outside", a);
            prop_assert!((a.width() - items[moves[k].0].width()).abs() < 1e-9);
            for o in &obstacles {
                prop_assert!(gap(*a, *o) >= spacing - 1e-6, "{:?} near obstacle {:?}", a, o);
            }
            for b in &placed[k + 1..] {
                prop_assert!(gap(*a, *b) >= spacing - 1e-6, "{:?} near {:?}", a, b);
            }
        }
        prop_assert_eq!(
            placement::pack_around(&keyed, &obstacles, AREA, spacing),
            (moves, missed)
        );
    }

    /// Only the chosen visible objects move; every other visible one with a
    /// box is fixed, hidden ones are neither.
    #[test]
    fn only_the_chosen_ones_are_packed(
        boxes in prop::collection::vec(any_box(), 1..10),
        flags in prop::collection::vec((any::<bool>(), any::<bool>()), 10),
    ) {
        let objects: Vec<AutoObject<usize>> = boxes
            .iter()
            .enumerate()
            .map(|(k, b)| AutoObject { key: k, visible: flags[k].0, bounds: Some(*b), may_turn: true, turned_bounds: None, frame: None })
            .collect();
        let chosen: Vec<usize> = (0..boxes.len()).filter(|k| flags[*k].1).collect();
        let plan = placement::auto_arrange(&objects, &chosen, AREA, 5.0, false, &Default::default());
        for (k, _) in &plan.moves {
            prop_assert!(objects[*k].visible);
            prop_assert!(chosen.is_empty() || chosen.contains(k));
        }
        for k in &plan.fixed {
            prop_assert!(objects[*k].visible && !chosen.is_empty() && !chosen.contains(k));
        }
        let all = plan.moves.len() + plan.did_not_fit.len() + plan.fixed.len();
        prop_assert_eq!(all, objects.iter().filter(|o| o.visible).count());
        for k in &plan.hidden {
            prop_assert!(!objects[*k].visible && chosen.contains(k));
        }
        let hidden_chosen = chosen.iter().filter(|k| !objects[**k].visible).count();
        prop_assert_eq!(plan.hidden.len(), hidden_chosen);
    }
}

#[test]
fn an_untraced_picture_is_packed_around_by_its_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    // The picture sits at the top-left, where the first packed object
    // would go.
    let pic = blank_picture(&mut s, &dir, Point::new(5.0, 5.0));
    let pic_box = boxed(&s, pic);
    let a = rect_at(&mut s, 40.0, 40.0, Point::new(200.0, 200.0));
    let b = rect_at(&mut s, 30.0, 20.0, Point::new(100.0, 250.0));
    run(&mut s, "object.select", json!({ "ids": [a, b] }));
    let r = run(&mut s, "arrange.auto", json!({ "spacing_mm": 5.0 }));
    assert_eq!(ids(&r["placed"]), vec![a, b], "{r}");
    assert_eq!(ids(&r["fixed"]), vec![pic], "{r}");
    assert_eq!(boxed(&s, pic), pic_box, "the picture did not move");
    for id in [a, b] {
        let bx = boxed(&s, id);
        assert!(
            gap(bx, pic_box) >= 5.0 - TOL,
            "{bx:?} near the picture {pic_box:?}"
        );
    }
}

#[test]
fn a_selected_untraced_picture_is_packed_by_its_image() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let wall = rect_at(&mut s, 100.0, 100.0, Point::new(5.0, 5.0));
    let pic = blank_picture(&mut s, &dir, Point::new(200.0, 200.0));
    let size = boxed(&s, pic).size();
    run(&mut s, "object.select", json!({ "ids": [pic] }));
    let r = run(&mut s, "arrange.auto", json!({ "spacing_mm": 5.0 }));
    assert_eq!(ids(&r["placed"]), vec![pic], "{r}");
    assert!(ids(&r["did_not_fit"]).is_empty(), "{r}");
    let b = boxed(&s, pic);
    assert!((b.width() - size.width).abs() < TOL && (b.height() - size.height).abs() < TOL);
    // Right of the wall, at the top.
    assert!(
        (b.x0 - 110.0).abs() < TOL && (b.y0 - 5.0).abs() < TOL,
        "{b:?}"
    );
    assert!(gap(b, boxed(&s, wall)) >= 5.0 - TOL);
}

#[test]
fn hidden_selected_objects_stay_and_are_listed() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = rect_at(&mut s, 40.0, 40.0, Point::new(200.0, 200.0));
    let h = rect_at(&mut s, 30.0, 30.0, Point::new(100.0, 100.0));
    let other = rect_at(&mut s, 30.0, 30.0, Point::new(250.0, 20.0));
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [h], "visible": false }),
    );
    let h_before = boxed(&s, h);
    run(&mut s, "object.select", json!({ "ids": [a, h] }));
    let r = run(&mut s, "arrange.auto", json!({}));
    assert_eq!(ids(&r["placed"]), vec![a], "{r}");
    assert_eq!(ids(&r["hidden"]), vec![h], "{r}");
    assert_eq!(ids(&r["fixed"]), vec![other], "{r}");
    assert!(ids(&r["did_not_fit"]).is_empty(), "{r}");
    assert_eq!(boxed(&s, h), h_before);
    // Nothing selected: hidden objects are skipped, not listed.
    run(&mut s, "object.select", json!({ "ids": [] }));
    let r = run(&mut s, "arrange.auto", json!({}));
    assert!(ids(&r["hidden"]).is_empty(), "{r}");
    assert_eq!(boxed(&s, h), h_before);
}

#[test]
fn heights_equal_but_for_float_noise_go_in_id_order() {
    // Key 2 is taller by 1e-12 mm: noise, not a real difference.
    let items = [
        (2u32, Rect::new(0.0, 0.0, 30.0, 20.0 + 1e-12)),
        (1u32, Rect::new(100.0, 100.0, 50.0 + 100.0, 120.0)),
    ];
    let (moves, missed) = placement::pack_around(&items, &[], AREA, 5.0);
    assert!(missed.is_empty());
    assert_eq!(moves[0].0, 1, "id order, not the noise");
    assert_eq!(moves[0].1, Point::new(5.0, 5.0) - Point::new(100.0, 100.0));
    assert_eq!(moves[1].0, 2);
    // The second sits right of the first, on the same row.
    assert!((items[0].1 + moves[1].1).x0 - 60.0 < 1e-9);
    // In the other order the result is the same.
    let swapped = [items[1], items[0]];
    assert_eq!(placement::pack_around(&swapped, &[], AREA, 5.0).0, moves);
}

#[test]
fn rotated_objects_are_packed_and_packed_around_by_their_box() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let fixed = rect_at(&mut s, 80.0, 30.0, Point::new(20.0, 20.0));
    let packed = rect_at(&mut s, 60.0, 20.0, Point::new(150.0, 200.0));
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [fixed, packed], "degrees": 30.0, "about": "each" }),
    );
    let fixed_box = boxed(&s, fixed);
    let size = boxed(&s, packed).size();
    let angle = s
        .doc()
        .document
        .get(ObjectId(packed))
        .unwrap()
        .transform
        .rotation_deg;
    run(&mut s, "object.select", json!({ "ids": [packed] }));
    let r = run(&mut s, "arrange.auto", json!({ "spacing_mm": 5.0 }));
    assert_eq!(ids(&r["placed"]), vec![packed], "{r}");
    let b = boxed(&s, packed);
    assert_eq!(boxed(&s, fixed), fixed_box, "the obstacle did not move");
    assert!((b.width() - size.width).abs() < TOL && (b.height() - size.height).abs() < TOL);
    assert_eq!(
        s.doc()
            .document
            .get(ObjectId(packed))
            .unwrap()
            .transform
            .rotation_deg,
        angle,
        "still turned"
    );
    assert!(within(b, AREA), "{b:?}");
    assert!(gap(b, fixed_box) >= 5.0 - TOL, "{b:?} near {fixed_box:?}");
}

#[test]
fn a_chosen_object_without_a_box_does_not_fit() {
    let objects = [
        AutoObject {
            key: 1u8,
            visible: true,
            bounds: None,
            may_turn: true,
            turned_bounds: None,
            frame: None,
        },
        AutoObject {
            key: 2,
            visible: true,
            bounds: Some(Rect::new(0.0, 0.0, 10.0, 10.0)),
            may_turn: true,
            turned_bounds: None,
            frame: None,
        },
        AutoObject {
            key: 3,
            visible: true,
            bounds: None,
            may_turn: true,
            turned_bounds: None,
            frame: None,
        },
    ];
    let plan = placement::auto_arrange(&objects, &[1, 2], AREA, 5.0, false, &Default::default());
    assert_eq!(plan.did_not_fit, vec![1]);
    assert_eq!(plan.moves, vec![(2, Vec2::new(5.0, 5.0))]);
    // Without a box there is nothing to keep clear of.
    assert!(plan.fixed.is_empty());
}

fn item(key: u32, w: f64, h: f64, turned: Option<Vec2>) -> placement::PackItem<u32> {
    placement::PackItem {
        key,
        bounds: Rect::new(0.0, 0.0, w, h),
        turned,
    }
}

/// The bottom tallest first alone gives, through `pack`.
fn tallest_only_bottom(items: &[placement::PackItem<u32>], area: Rect, spacing: f64) -> f64 {
    // One item per `pack` call, taller ones first, the earlier ones as
    // obstacles: what a single tallest-first run does.
    let mut sorted = items.to_vec();
    sorted.sort_by(|a, b| b.bounds.height().total_cmp(&a.bounds.height()));
    let mut taken: Vec<Rect> = Vec::new();
    let mut bottom = area.y0;
    for it in sorted {
        let p = placement::pack(&[it], &taken, area, spacing);
        let d = p.placed[0].delta;
        let r = it.bounds + d;
        taken.push(r);
        bottom = bottom.max(r.y1);
    }
    bottom
}

#[test]
fn pack_keeps_today_when_tallest_first_is_best() {
    // The scene of the first test: tallest first (60, 50, 30) wins.
    let items = [
        (0u32, Rect::new(0.0, 0.0, 50.0, 30.0)),
        (1u32, Rect::new(0.0, 0.0, 40.0, 60.0)),
        (2u32, Rect::new(0.0, 0.0, 70.0, 20.0)),
    ];
    let (moves, missed) = placement::pack_around(&items, &[], AREA, 5.0);
    assert!(missed.is_empty());
    assert_eq!(
        moves,
        vec![
            (1, Vec2::new(5.0, 5.0)),
            (0, Vec2::new(50.0, 5.0)),
            (2, Vec2::new(105.0, 5.0)),
        ]
    );
}

#[test]
fn pack_tries_other_orders() {
    let area = Rect::new(0.0, 0.0, 100.0, 1000.0);
    // The brief's 60x10 / 40x30 / 40x30 / 100x5 set gives 45 in every
    // order, so this set (found by search) is used: tallest first ends at
    // 70, another order at 55.
    let items = [
        item(0, 20.0, 35.0, None),
        item(1, 80.0, 15.0, None),
        item(2, 50.0, 20.0, None),
        item(3, 40.0, 35.0, None),
    ];
    let tallest = tallest_only_bottom(&items, area, 0.0);
    assert_eq!(tallest, 70.0);
    let packing = placement::pack(&items, &[], area, 0.0);
    assert!(packing.bottom < tallest, "{} vs {tallest}", packing.bottom);
    assert_eq!(packing.bottom, 55.0);
}

#[test]
fn pack_is_deterministic_under_shuffle() {
    let base: Vec<placement::PackItem<u32>> = (0..12)
        .map(|k| {
            item(
                k,
                10.0 + (k * 7 % 13) as f64,
                8.0 + (k * 5 % 11) as f64,
                None,
            )
        })
        .collect();
    let want = placement::pack(&base, &[], AREA, 2.0);
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..50 {
        let mut v = base.clone();
        for i in (1..v.len()).rev() {
            v.swap(i, (next() % (i as u64 + 1)) as usize);
        }
        assert_eq!(placement::pack(&v, &[], AREA, 2.0), want);
    }
}

#[test]
fn an_item_that_may_not_turn_never_turns() {
    let area = Rect::new(0.0, 0.0, 20.0, 200.0);
    let p = placement::pack(&[item(0, 90.0, 10.0, None)], &[], area, 0.0);
    assert!(p.placed.is_empty());
    assert_eq!(p.did_not_fit, vec![0]);
}

#[test]
fn a_long_item_turns_when_that_fits() {
    let area = Rect::new(0.0, 0.0, 20.0, 200.0);
    let p = placement::pack(
        &[item(0, 90.0, 10.0, Some(Vec2::new(10.0, 90.0)))],
        &[],
        area,
        0.0,
    );
    assert!(p.did_not_fit.is_empty());
    assert!(p.placed[0].turned);
    assert_eq!(p.bottom, 90.0);
    assert_eq!(p.right, 10.0);
}

#[test]
fn equal_spots_keep_the_item_as_it_is() {
    let p = placement::pack(
        &[item(0, 10.0, 10.0, Some(Vec2::new(10.0, 10.0)))],
        &[],
        AREA,
        0.0,
    );
    assert!(!p.placed[0].turned);
}

#[test]
fn pack_is_deterministic_under_shuffle_with_turnable_items() {
    let area = Rect::new(0.0, 0.0, 120.0, 1000.0);
    let base: Vec<placement::PackItem<u32>> = (0..14)
        .map(|k| {
            let (w, h) = (12.0 + (k * 11 % 17) as f64 * 5.0, 6.0 + (k * 5 % 9) as f64);
            let turned = (k % 3 != 0).then(|| Vec2::new(h, w));
            item(k, w, h, turned)
        })
        .collect();
    let want = placement::pack(&base, &[], area, 2.0);
    assert!(
        want.placed.iter().any(|p| p.turned),
        "the scene turns something: {want:?}"
    );
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..50 {
        let mut v = base.clone();
        for i in (1..v.len()).rev() {
            v.swap(i, (next() % (i as u64 + 1)) as usize);
        }
        assert_eq!(placement::pack(&v, &[], area, 2.0), want);
    }
}

#[test]
fn the_turned_shape_wins_when_as_high_and_strictly_nearer_the_left() {
    // An obstacle at x 10..30 leaves a slot 10 wide at the top left. As
    // it is (30 x 10) the item's best spot is x 30 on the top row; turned
    // (10 x 30) it fits the slot at x 0: as high, strictly nearer the left.
    let area = Rect::new(0.0, 0.0, 100.0, 100.0);
    let obstacles = [Rect::new(10.0, 0.0, 30.0, 25.0)];
    let p = placement::pack(
        &[item(0, 30.0, 10.0, Some(Vec2::new(10.0, 30.0)))],
        &obstacles,
        area,
        0.0,
    );
    assert_eq!(p.placed.len(), 1);
    assert!(p.placed[0].turned, "{p:?}");
    assert_eq!(p.placed[0].delta, Vec2::new(0.0, 0.0));
    // Without the turn it goes to the same height, further right.
    let q = placement::pack(&[item(0, 30.0, 10.0, None)], &obstacles, area, 0.0);
    assert_eq!(q.placed[0].delta, Vec2::new(30.0, 0.0));
}

/// The rotation of `id`.
fn rotation(s: &Session, id: u64) -> f64 {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .rotation_deg
}

fn centre(s: &Session, id: u64) -> Point {
    s.doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .transform
        .center_mm
}

/// A 250 x 20 bar, and a tall obstacle at the right that leaves a free
/// column 200 mm wide (with the 5 mm spacing) on the left of the area:
/// too narrow for the bar as it is, tall enough for it turned.
fn narrow_scene(s: &mut Session) -> (u64, u64) {
    let wall = rect_at(s, 80.0, 290.0, Point::new(210.0, 5.0));
    let bar = rect_at(s, 250.0, 20.0, Point::new(10.0, 120.0));
    (bar, wall)
}

#[test]
fn turning_is_off_by_default() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let (bar, _) = narrow_scene(&mut s);
    let r = run(&mut s, "arrange.auto", json!({ "ids": [bar] }));
    assert_eq!(ids(&r["did_not_fit"]), vec![bar], "{r}");
    assert!(ids(&r["turned"]).is_empty(), "{r}");
    assert_eq!(rotation(&s, bar), 0.0);
}

#[test]
fn allow_turning_turns_about_the_centre_in_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let (bar, wall) = narrow_scene(&mut s);
    let wall_box = boxed(&s, wall);
    let before = (rotation(&s, bar), centre(&s, bar));
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "arrange.auto",
        json!({ "ids": [bar], "allow_turning": true }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(ids(&r["placed"]), vec![bar], "{r}");
    assert_eq!(ids(&r["turned"]), vec![bar], "{r}");
    assert_eq!(rotation(&s, bar), 90.0);
    let b = boxed(&s, bar);
    assert!((b.width() - 20.0).abs() < TOL, "{b:?}");
    assert!((b.height() - 250.0).abs() < TOL, "{b:?}");
    assert!(within(b, AREA), "{b:?}");
    assert!(gap(b, wall_box) >= 5.0 - TOL, "{b:?} near {wall_box:?}");
    // The top-left spot of the free column.
    assert!(
        (b.x0 - AREA.x0).abs() < TOL && (b.y0 - AREA.y0).abs() < TOL,
        "{b:?}"
    );
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((rotation(&s, bar), centre(&s, bar)), before);
}

#[test]
fn a_turned_group_turns_as_a_whole_about_its_box_centre() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let wall = rect_at(&mut s, 80.0, 290.0, Point::new(210.0, 5.0));
    let a = rect_at(&mut s, 250.0, 10.0, Point::new(10.0, 120.0));
    let b = rect_at(&mut s, 30.0, 10.0, Point::new(10.0, 135.0));
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let before = (boxed(&s, a), boxed(&s, b));
    let r = run(
        &mut s,
        "arrange.auto",
        json!({ "ids": [g], "allow_turning": true }),
    );
    assert_eq!(ids(&r["turned"]), vec![g], "{r}");
    assert_eq!(ids(&r["placed"]), vec![g], "{r}");
    assert_eq!((rotation(&s, a), rotation(&s, b)), (90.0, 90.0));
    let group = s.doc().document.group_node(ObjectId(g)).unwrap();
    assert_eq!(group.rotation_deg, 90.0);
    // The group's box is the swapped one, and the members keep their
    // places in it, turned with it: b stays left of a (turned clockwise,
    // the bar that was on top is now on the right).
    let (na, nb) = (boxed(&s, a), boxed(&s, b));
    let whole = na.union(nb);
    assert!((whole.width() - 25.0).abs() < TOL, "{whole:?}");
    assert!((whole.height() - 250.0).abs() < TOL, "{whole:?}");
    assert!(within(whole, AREA), "{whole:?}");
    assert!(gap(whole, boxed(&s, wall)) >= 5.0 - TOL);
    assert!(nb.x1 <= na.x0 + TOL, "{na:?} {nb:?}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((boxed(&s, a), boxed(&s, b)), before);
    assert_eq!(
        s.doc()
            .document
            .group_node(ObjectId(g))
            .unwrap()
            .rotation_deg,
        0.0
    );
}

#[test]
fn a_group_holding_a_test_pattern_never_turns() {
    // A member that may not turn stands for the pattern here; the
    // command-level twin is `auto_arrange_never_turns_a_test_pattern`.
    let leaves = [
        (
            7u32,
            AutoObject {
                key: 1u32,
                visible: true,
                bounds: Some(Rect::new(0.0, 0.0, 60.0, 40.0)),
                may_turn: false,
                turned_bounds: Some(swapped(Rect::new(0.0, 0.0, 60.0, 40.0))),
                frame: None,
            },
        ),
        (
            7u32,
            AutoObject {
                key: 2u32,
                visible: true,
                bounds: Some(Rect::new(0.0, 50.0, 250.0, 60.0)),
                may_turn: true,
                turned_bounds: Some(swapped(Rect::new(0.0, 50.0, 250.0, 60.0))),
                frame: None,
            },
        ),
    ];
    let units = placement::auto_units(&leaves);
    assert_eq!(units.len(), 1);
    assert!(
        !units[0].may_turn,
        "a group may turn only if all members may"
    );
    let area = Rect::new(0.0, 0.0, 200.0, 1000.0);
    let plan = placement::auto_arrange(&units, &[], area, 5.0, true, &Default::default());
    assert_eq!(plan.did_not_fit, vec![7]);
    assert!(plan.turned.is_empty());
    assert!(plan.moves.is_empty());
    // Every member may turn: the same group turns and fits.
    let free: Vec<(u32, AutoObject<u32>)> = leaves
        .iter()
        .map(|(u, o)| {
            (
                *u,
                AutoObject {
                    may_turn: true,
                    ..*o
                },
            )
        })
        .collect();
    let plan = placement::auto_arrange(
        &placement::auto_units(&free),
        &[],
        area,
        5.0,
        true,
        &Default::default(),
    );
    let unit = placement::auto_units(&free)[0].bounds.unwrap();
    assert_eq!(plan.turned, vec![(7, unit.center(), 90.0)]);
    // The group's turned box is the members' turned boxes about the
    // group's centre: the swapped group box.
    let tb = placement::auto_units(&free)[0].turned_bounds.unwrap();
    let want = swapped(unit);
    for (a, b) in [
        (tb.x0, want.x0),
        (tb.y0, want.y0),
        (tb.x1, want.x1),
        (tb.y1, want.y1),
    ] {
        assert!((a - b).abs() < 1e-9, "{tb:?} vs {want:?}");
    }
}

/// `b` turned a quarter turn about its centre, for rectangles.
fn swapped(b: Rect) -> Rect {
    Rect::from_center_size(b.center(), (b.height(), b.width()))
}

/// An SVG shape `body` on a 400 mm page, moved so its box starts at `at`.
fn shape_at(s: &mut Session, body: &str, at: Point) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400mm" height="400mm" viewBox="0 0 400 400">{body}</svg>"#
    );
    let id = run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "shape" }),
    )["id"]
        .as_u64()
        .unwrap();
    let b = boxed(s, id);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": at.x - b.x0, "dy_mm": at.y - b.y0 }),
    );
    id
}

/// The curved and overcut shapes of the flush tests, each a long piece
/// that only fits turned.
fn flush_shapes() -> Vec<(&'static str, Option<f64>)> {
    vec![
        (
            r#"<ellipse cx="200" cy="200" rx="123.37" ry="9.71"/>"#,
            None,
        ),
        (
            r#"<rect x="10" y="10" width="243.3" height="17.9" rx="6.1"/>"#,
            Some(5.0),
        ),
        (
            r#"<path d="M10 10 C 90 -20, 170 40, 251 12 L 248 31 C 170 52, 90 2, 12 29 Z"/>"#,
            None,
        ),
        (
            r#"<ellipse cx="200" cy="200" rx="120.3" ry="8.7" fill="none" stroke="black" stroke-width="2.3"/>"#,
            None,
        ),
        (
            r#"<path d="M10 10 C 90 -20, 170 40, 251 12" fill="none" stroke="black" stroke-width="3.1" stroke-linejoin="miter"/>"#,
            Some(2.0),
        ),
        (
            r#"<path d="M 10 10 L 200 10 C 220 10, 240 -5, 262 20 C 240 0.05, 220 30, 200 30 L 10 30 Z"/>"#,
            None,
        ),
    ]
}

#[test]
fn a_turned_curved_shape_flush_with_its_neighbours_keeps_the_spacing() {
    for (k, (body, overcut)) in flush_shapes().into_iter().enumerate() {
        let dir = tempfile::tempdir().unwrap();
        // The true turned box, from a turn by object.rotate elsewhere.
        let turned_size = {
            let mut probe = session(&dir);
            let id = shape_at(&mut probe, body, Point::new(10.0, 120.0));
            if let Some(o) = overcut {
                run(
                    &mut probe,
                    "object.set_cut_options",
                    json!({ "ids": [id], "overcut_mm": o }),
                );
            }
            run(
                &mut probe,
                "object.rotate",
                json!({ "ids": [id], "degrees": 90.0 }),
            );
            boxed(&probe, id).size()
        };
        let mut s = session(&dir);
        // A wall right of the piece and a floor under it, each exactly the
        // spacing away from the true turned box at the top-left corner.
        let right = AREA.x0 + turned_size.width + 5.0;
        let bottom = AREA.y0 + turned_size.height + 5.0;
        let wall = rect_at(&mut s, 60.0, 280.0, Point::new(right, 5.0));
        let floor = rect_at(&mut s, 60.0, 10.0, Point::new(5.0, bottom));
        let id = shape_at(&mut s, body, Point::new(30.0, 120.0));
        if let Some(o) = overcut {
            run(
                &mut s,
                "object.set_cut_options",
                json!({ "ids": [id], "overcut_mm": o }),
            );
        }
        let plan_turned = {
            let r = run(
                &mut s,
                "arrange.auto",
                json!({ "ids": [id], "allow_turning": true }),
            );
            assert_eq!(ids(&r["placed"]), vec![id], "shape {k}: {r}");
            assert_eq!(ids(&r["turned"]), vec![id], "shape {k}: {r}");
            r
        };
        let b = boxed(&s, id);
        assert!(within(b, AREA), "shape {k}: {b:?} {plan_turned}");
        for other in [wall, floor] {
            let o = boxed(&s, other);
            assert!(gap(b, o) >= 5.0 - 1e-6, "shape {k}: {b:?} near {o:?}");
        }
    }
}

/// A session on a roll fed without a mat, `width` mm wide (its cutting
/// area is 10 mm narrower) and 1000 mm long.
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
fn auto_arrange_never_turns_a_test_pattern() {
    // A Quick check 300 mm wide on a roll whose cutting area is 140 mm
    // wide: it fits only turned, and a test pattern never turns.
    let dir = tempfile::tempdir().unwrap();
    let mut s = narrow_roll_session(&dir, 150.0);
    let r = run(&mut s, "tools.test_patterns", json!({ "width_mm": 300 }));
    let id = r["id"].as_u64().unwrap();
    assert!(r["height_mm"].as_f64().unwrap() < 140.0, "{r}");
    let before = boxed(&s, id);
    let r = run(
        &mut s,
        "arrange.auto",
        json!({ "ids": [id], "allow_turning": true }),
    );
    assert!(ids(&r["turned"]).is_empty(), "{r}");
    assert_eq!(ids(&r["did_not_fit"]), vec![id], "{r}");
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    assert_eq!(o.transform.rotation_deg, 0.0);
    assert_eq!(boxed(&s, id), before);
    // A plain object of the same size does turn: the roll has room for it.
    let other = rect_at(&mut s, 300.0, 60.0, Point::new(5.0, 400.0));
    let r = run(
        &mut s,
        "arrange.auto",
        json!({ "ids": [other], "allow_turning": true }),
    );
    assert_eq!(ids(&r["turned"]), vec![other], "{r}");
}

#[test]
fn an_auto_arrange_group_packs_by_its_frame_and_never_turns() {
    let frame = Rect::new(10.0, 10.0, 110.0, 60.0);
    let member = |key: u32, b: Rect| AutoObject {
        key,
        visible: true,
        bounds: Some(b),
        may_turn: true,
        turned_bounds: Some(swapped(b)),
        frame: Some((50u32, frame)),
    };
    let leaves = [
        // Two members of Auto-arrange group 50 (one waits below its frame,
        // one has no box yet), and a loose object of the same plain group.
        (7u32, member(1, Rect::new(20.0, 20.0, 30.0, 30.0))),
        (
            7u32,
            AutoObject {
                bounds: None,
                ..member(2, Rect::ZERO)
            },
        ),
        (7u32, member(3, Rect::new(20.0, 70.0, 30.0, 80.0))),
        (
            7u32,
            AutoObject {
                key: 4,
                visible: true,
                bounds: Some(Rect::new(120.0, 0.0, 130.0, 20.0)),
                may_turn: true,
                turned_bounds: None,
                frame: None,
            },
        ),
    ];
    let units = placement::auto_units(&leaves);
    assert_eq!(units.len(), 1);
    assert_eq!(units[0].bounds, Some(Rect::new(10.0, 0.0, 130.0, 60.0)));
    assert!(!units[0].may_turn);
    assert_eq!(units[0].turned_bounds, None);
}
