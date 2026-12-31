//! Arrange once by shape (`arrange.auto` with `fit: shapes`): it is never
//! worse than by boxes, and nothing stands nearer than asked for. The
//! distances here are those between the lines of the planned job.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use flatcraft_core::document::ObjectId;
use flatcraft_engine::commands::arrange::STOPPED;
use flatcraft_engine::earlier::{self, Look};
use flatcraft_engine::handwriting::Pace;
use flatcraft_engine::session::{CommandError, Origin, UnlockedHook};
use flatcraft_engine::shape_pack::Outline;
use flatcraft_engine::unlocked;
use flatcraft_path::plan::ToolpathKind;
use kurbo::{Point, Rect};
use serde_json::{Value, json};

use crate::cut_list_sheet::Shop;
use crate::earlier::{MAT, frozen, key, window};
use crate::earlier_place::{agent, at, fresh, near_ids, off_lock};
use crate::shape_pack::{Rng, distance, in_a_hole};

/// The cutting area of the mat, with the slack of a box.
const AREA: Rect = Rect::new(4.998, 4.998, 299.802, 299.802);

/// How much nearer than asked for is float noise and the plan's short lines.
const NOISE: f64 = 1e-3;

/// A "C" of `w` x `h` with arms `t` wide, open to the right.
pub(crate) fn cee(w: f64, h: f64, t: f64) -> String {
    format!("M0 0H{w}V{t}H{t}V{}H{w}V{h}H0Z", h - t)
}

/// An "L", which no turn and no mirror gives back.
pub(crate) fn ell(w: f64, h: f64, t: f64) -> String {
    format!("M0 0H{t}V{}H{w}V{h}H0Z", h - t)
}

pub(crate) fn all(shop: &Shop) -> Vec<u64> {
    let doc = &shop.s.doc().document;
    doc.objects.iter().map(|o| o.id.0).collect()
}

/// Arranges the design as an agent does.
pub(crate) fn arrange(shop: &mut Shop, params: Value) -> Value {
    let mut full = json!({ "ids": all(shop), "spacing_mm": 2.0 });
    for (key, value) in params.as_object().unwrap() {
        full[key] = value.clone();
    }
    agent(shop, "arrange.auto", full)
}

pub(crate) fn design(shop: &Shop) -> String {
    format!("{:?}", shop.s.doc().document)
}

/// The lines the planned job cuts, object by object.
pub(crate) fn cut(shop: &Shop) -> BTreeMap<u64, Outline> {
    let mut all: BTreeMap<u64, Outline> = BTreeMap::new();
    let job = frozen(&shop.s);
    for step in &job.steps {
        for t in &step.result.as_ref().unwrap().plan.toolpaths {
            if t.kind == ToolpathKind::Cut {
                let own = all.entry(t.source.object.0).or_default();
                own.loops.push((t.points.clone(), false));
            }
        }
    }
    all
}

/// Whether all objects keep `spacing` as they are cut, and lie on the mat.
#[track_caller]
pub(crate) fn keeps(shop: &Shop, spacing: f64) {
    let cut: Vec<(u64, Outline)> = cut(shop).into_iter().collect();
    for (n, (a, own)) in cut.iter().enumerate() {
        let b = own.bounds().unwrap();
        assert!(AREA.union(b) == AREA, "{a} at {b:?}");
        for (b, other) in &cut[..n] {
            let d = distance(own, other);
            assert!(d >= spacing - NOISE, "{a} is {d} from {b}");
            assert!(!in_a_hole(own, other) && !in_a_hole(other, own), "{a} {b}");
        }
    }
}

pub(crate) fn bottom(shop: &Shop) -> f64 {
    let all = all(shop).into_iter().map(|id| at(&shop.s, id).y1);
    all.fold(0.0, f64::max)
}

pub(crate) fn undo(shop: &mut Shop) {
    shop.run("edit.undo", json!({}));
}

/// Five "C"s with something for each bay.
pub(crate) fn bays(shop: &mut Shop) {
    for n in 0..5 {
        let x = 6.0 + 50.0 * f64::from(n);
        shop.shape("c", [x, 6.0, 80.0, 60.0], &cee(80.0, 60.0, 8.0));
        shop.rect("in", [x, 120.0, 60.0, 36.0]);
    }
}

#[test]
fn a_piece_goes_into_the_bay_of_another_one() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let was = design(&shop);
    let boxes = arrange(&mut shop, json!({}));
    let by_boxes = bottom(&shop);
    undo(&mut shop);
    assert!(design(&shop) == was);

    let done = arrange(&mut shop, json!({ "fit": "shapes" }));
    assert_eq!(done["fit_used"], "shapes", "{done}");
    assert_eq!(done["placed"].as_array().unwrap().len(), 10, "{done}");
    assert_eq!(done["why_boxes"], Value::Null, "{done}");
    assert_eq!(done["more_placed"], 0, "{done}");
    let shorter = done["shorter_mm"].as_f64().unwrap();
    assert!(shorter > 30.0, "{done}");
    assert!((by_boxes - bottom(&shop) - shorter).abs() < 1e-6, "{done}");
    keeps(&shop, 2.0);
    let said = agent(&mut shop, "document.check", json!({}));
    assert_eq!(said["issues"], json!([]), "{said}");
    // One step, and by boxes nothing is new in the answer.
    undo(&mut shop);
    assert!(design(&shop) == was);
    for own in ["fit_used", "shorter_mm", "more_placed", "why_boxes"] {
        assert!(boxes.get(own).is_none(), "{boxes}");
    }
    // The same again.
    let again = arrange(&mut shop, json!({ "fit": "shapes" }));
    assert_eq!(again, done);
}

/// An object that stays is one to go around by its shape, at the spacing.
#[test]
fn a_piece_goes_into_the_bay_of_an_object_that_stays() {
    let mut shop = Shop::new(MAT);
    let c = shop.shape("c", [6.0, 6.0, 288.0, 200.0], &cee(288.0, 200.0, 8.0));
    let stays = at(&shop.s, c);
    let r = shop.rect("r", [30.0, 230.0, 60.0, 36.0]);
    let done = arrange(&mut shop, json!({ "ids": [r], "fit": "shapes" }));
    assert_eq!(done["fit_used"], "shapes", "{done}");
    assert_eq!(done["fixed"], json!([c]), "{done}");
    let (c, r) = (at(&shop.s, c), at(&shop.s, r));
    assert_eq!(c, stays);
    // As far into the corner as the spacing lets it.
    let corner = Point::new(c.x0 + 10.0, c.y0 + 10.0);
    assert!(r.origin().distance(corner) < 0.01, "{r:?}");
    keeps(&shop, 2.0);
}

/// Curves are short lines for the packer: what these are off by is room too.
#[test]
fn curves_keep_the_distance() {
    let mut shop = Shop::new(MAT);
    for n in 0..24 {
        let (x, r) = (6.0 + 9.0 * f64::from(n), 20.0 + 0.3 * f64::from(n % 4));
        let d = 2.0 * r;
        let path = format!("M0 {r}A{r} {r} 0 0 1 {d} {r}A{r} {r} 0 0 1 0 {r}Z");
        shop.shape("o", [x, 20.0, d, d], &path);
    }
    let done = arrange(&mut shop, json!({ "fit": "shapes" }));
    assert_eq!(done["fit_used"], "shapes", "{done}");
    // By centre and radius it is exact.
    let ids = all(&shop);
    for (n, a) in ids.iter().enumerate() {
        for b in &ids[..n] {
            let (a, b) = (at(&shop.s, *a), at(&shop.s, *b));
            let d = a.center().distance(b.center()) - (a.width() + b.width()) / 2.0;
            assert!(d >= 2.0 - 1e-4, "{d}");
        }
    }
    keeps(&shop, 2.0);
}

/// Where by shape is not better, everything is as by boxes to the last bit.
#[test]
fn what_is_not_better_is_by_boxes() {
    for turning in [false, true] {
        let mut shop = Shop::new(MAT);
        for n in 0..7 {
            let n = f64::from(n);
            // With turns they make one row, which cannot be shorter.
            let (w, h) = match turning {
                false => (31.7 + n * 7.3, 61.1 - n * 5.9),
                true => (31.7 + n * 2.1, 50.3),
            };
            shop.rect("r", [6.0 + n * 9.0, 7.0 * n, w, h]);
        }
        let mut replies = Vec::new();
        for params in [
            json!({ "allow_turning": turning }),
            json!({ "allow_turning": turning, "fit": "boxes" }),
            json!({ "allow_turning": turning, "fit": "shapes" }),
        ] {
            let done = arrange(&mut shop, params);
            assert_eq!(done["did_not_fit"], json!([]), "{done}");
            replies.push((done, design(&shop)));
            undo(&mut shop);
        }
        assert!(replies[0] == replies[1], "{turning}");
        let (lost, there) = replies.pop().unwrap();
        assert_eq!(lost["fit_used"], "boxes", "{lost}");
        assert!(there == replies[0].1, "{turning}");
        assert_eq!(lost["shorter_mm"], 0.0, "{lost}");
        assert!(lost["why_boxes"].as_str().unwrap().contains("by boxes"));
        for own in ["placed", "did_not_fit", "fixed", "hidden", "turned"] {
            assert_eq!(lost[own], replies[0].0[own], "{own}");
        }
    }
}

/// Its pieces fit into each other worse than their boxes do.
#[test]
fn the_folded_paper_star_stays_as_it_was() {
    let sample = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/samples/folded-paper-star.flatcraft"
    );
    let mut there = Vec::new();
    for fit in ["boxes", "shapes"] {
        let mut shop = Shop::new(MAT);
        shop.run("project.open", json!({ "path": sample }));
        let done = arrange(&mut shop, json!({ "fit": fit }));
        if fit == "shapes" {
            assert_eq!(done["fit_used"], "boxes", "{done}");
        }
        there.push(design(&shop));
    }
    assert!(there[0] == there[1]);
}

#[test]
fn turned_objects_groups_and_mirrored_ones_land_where_they_were_planned() {
    let mut seen = std::collections::BTreeSet::new();
    for how in ["alone", "groups", "mirrored", "both"] {
        let mut shop = Shop::new(MAT);
        for n in 0..14 {
            let x = 6.0 + 17.0 * f64::from(n);
            let size = 40.0 + 2.3 * f64::from(n % 5);
            let path = ell(size, 60.0, 9.0);
            let id = shop.shape("l", [x, 20.0, size, 60.0], &path);
            let mut ids = vec![id];
            if how != "alone" && how != "mirrored" {
                ids.push(shop.rect("r", [x + size + 3.0, 70.0, 8.0, 20.0]));
                shop.run("object.group", json!({ "ids": ids }));
            }
            if how != "alone" && how != "groups" {
                shop.run("object.mirror", json!({ "ids": ids, "axis": "horizontal" }));
            }
            // Not only the quarters.
            if n % 4 == 3 {
                shop.run("object.rotate", json!({ "ids": ids, "degrees": 20.0 }));
            }
        }
        let was: Vec<f64> = turns(&shop);
        let params = json!({ "fit": "shapes", "allow_turning": true });
        let done = arrange(&mut shop, params);
        assert_eq!(done["fit_used"], "shapes", "{how}: {done}");
        assert_eq!(done["did_not_fit"], json!([]), "{how}: {done}");
        // The members of a group stand nearer to each other than that.
        if how == "alone" || how == "mirrored" {
            keeps(&shop, 2.0);
        } else {
            keeps_by_group(&shop, 2.0);
        }
        for (a, b) in was.iter().zip(turns(&shop)) {
            seen.insert((b - a).rem_euclid(360.0).round() as i64);
        }
    }
    assert!(seen.contains(&180) && seen.contains(&270), "{seen:?}");
}

fn turns(shop: &Shop) -> Vec<f64> {
    let doc = &shop.s.doc().document;
    let turns = doc.objects.iter().map(|o| o.transform.rotation_deg);
    turns.collect()
}

/// [`keeps`] between the groups.
#[track_caller]
pub(crate) fn keeps_by_group(shop: &Shop, spacing: f64) {
    let tree = shop.s.doc().document.tree();
    let cut: Vec<(u64, Outline)> = cut(shop).into_iter().collect();
    for (n, (a, own)) in cut.iter().enumerate() {
        let b = own.bounds().unwrap();
        assert!(AREA.union(b) == AREA, "{a} at {b:?}");
        for (b, other) in &cut[..n] {
            if tree.top(ObjectId(*a)) != tree.top(ObjectId(*b)) {
                let d = distance(own, other);
                assert!(d >= spacing - NOISE, "{a} is {d} from {b}");
            }
        }
    }
}

// --------------------------------------------------------------- what counts

/// A square and a sliver beside it that no blade cuts: with a line style the
/// job draws all of its edge, so the box and the outline hold it all.
#[test]
fn a_line_style_counts_with_all_that_is_drawn() {
    // 10 mm wide where the sliver is left out, else 30.
    let path = "M0 0H10V10H0Z M12 0H30V0.02H12Z";
    let whole = |b: Rect, id: u64, shop: &Shop| {
        let lines = cut(shop)[&id].bounds().unwrap();
        assert!(lines.width() > 25.0, "{lines:?}");
        let slack = b.inflate(0.001, 0.001);
        assert!(slack.union(lines) == slack, "{lines:?} in {b:?}");
    };
    for fit in ["boxes", "shapes"] {
        let mut shop = Shop::new(MAT);
        let mut ids = Vec::new();
        for n in 0..12 {
            let y = 6.0 + 12.0 * f64::from(n);
            ids.push(shop.shape("s", [50.0, y, 30.0, 10.0], path));
        }
        let solid = at(&shop.s, ids[0]);
        assert!((solid.width() - 10.0).abs() < 0.01, "{solid:?}");
        // One as a whole, one with a single line of that style.
        let fold = json!({ "ids": ids[..11], "style": "fold" });
        shop.run("object.set_line_style", fold);
        let one = json!({ "id": ids[11], "shapes": [{ "shape": 1 }], "style": "fold" });
        shop.run("shape.set_line_style", one);
        let params = json!({ "fit": fit, "spacing_mm": 3.0, "allow_turning": true });
        let done = arrange(&mut shop, params);
        assert_eq!(done["did_not_fit"], json!([]), "{fit}: {done}");
        for id in &ids[..11] {
            whole(at(&shop.s, *id), *id, &shop);
        }
        keeps(&shop, 3.0);
    }
}

/// The check for earlier cuts sees the same outline.
#[test]
fn a_line_style_counts_for_earlier_cuts_too() {
    for styled in [false, true] {
        // The bay of the "C" begins at 48 mm, and the sliver reaches out of it.
        let mut shop = cut_cee(5.0);
        let s = shop.shape(
            "s",
            [60.0, 100.0, 30.0, 10.0],
            "M20 0H30V10H20Z M0 5H18V5.02H0Z",
        );
        if styled {
            shop.run(
                "object.set_line_style",
                json!({ "ids": [s], "style": "fold" }),
            );
        }
        crate::earlier_place::read(&mut shop.s);
        let found = earlier::around::found(&shop.s, shop.s.doc()).unwrap();
        assert_eq!(!found.too_near.is_empty(), styled, "{found:?}");
    }
}

/// Copies, linked ones, hidden and skipped objects.
#[test]
fn everything_on_the_mat_counts_as_it_does_by_boxes() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let first = all(&shop)[0];
    shop.run("object.duplicate", json!({ "ids": [first] }));
    let ids = all(&shop);
    shop.run("object.link", json!({ "ids": [ids[2], ids[4]] }));
    let hidden = shop.rect("hidden", [6.0, 6.0, 280.0, 280.0]);
    shop.run(
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let skipped = shop.rect("skipped", [6.0, 200.0, 30.0, 30.0]);
    shop.run("object.set_cut", json!({ "ids": [skipped], "cut": false }));
    let done = arrange(&mut shop, json!({ "fit": "shapes" }));
    assert_eq!(done["fit_used"], "shapes", "{done}");
    assert_eq!(done["hidden"], json!([hidden]), "{done}");
    keeps(&shop, 2.0);
    // One that is not cut takes its room too.
    let skipped = at(&shop.s, skipped);
    for id in ids {
        let o = &cut(&shop)[&id];
        let edge = [(skipped.x0, skipped.y0), (skipped.x1, skipped.y1)];
        let corner = |p: (f64, f64)| (vec![Point::from(p)], false);
        let edge = Outline {
            loops: edge.map(corner).to_vec(),
        };
        assert!(distance(o, &edge) >= 2.0 - NOISE, "{id}");
    }
}

/// A picture without lines counts by its frame, and a test pattern stays the
/// right way round.
#[test]
fn pictures_and_test_patterns_go_with_the_shapes() {
    let mut shop = Shop::new(MAT);
    let path = shop.d.config.path().join("blank.png");
    image::GrayImage::from_pixel(300, 300, image::Luma([255]))
        .save(&path)
        .unwrap();
    let picture = shop.run("object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    shop.run("tools.test_patterns", json!({}));
    let pattern = *all(&shop).last().unwrap();
    assert_ne!(pattern, picture);
    bays(&mut shop);
    let was = turns(&shop);
    let params = json!({ "fit": "shapes", "allow_turning": true });
    let done = arrange(&mut shop, params);
    assert_eq!(done["fit_used"], "shapes", "{done}");
    assert_eq!(done["did_not_fit"], json!([]), "{done}");
    let n = all(&shop).iter().position(|id| *id == pattern).unwrap();
    assert_eq!(turns(&shop)[n], was[n]);
    keeps_by_group(&shop, 2.0);
    // Nothing is cut of the picture, so it is not among those.
    let doc = &shop.s.doc().document;
    let frame = flatcraft_engine::commands::placed_frame(doc.get(ObjectId(picture)).unwrap());
    let frame = flatcraft_engine::cutgeom::Traced::of_box(frame.unwrap()).outline;
    for (id, own) in cut(&shop) {
        assert!(distance(&own, &frame) >= 2.0 - NOISE, "{id}");
        assert!(!in_a_hole(&own, &frame) && !in_a_hole(&frame, &own), "{id}");
    }
}

/// A bridge over the mouth of the bay belongs to the piece: nothing goes on it.
#[test]
fn nothing_goes_on_a_bridge() {
    for bridged in [false, true] {
        let mut shop = Shop::new(MAT);
        let c = shop.shape("c", [6.0, 6.0, 80.0, 60.0], &cee(80.0, 60.0, 8.0));
        if bridged {
            let line = json!({ "points_mm": [[76.0, 10.0], [76.0, 62.0]] });
            let made = shop.run("object.add_bridge", line);
            assert_eq!(made["hosts"], json!([c]), "{made}");
        }
        let r = shop.rect("r", [6.0, 150.0, 60.0, 36.0]);
        // Beside them the mat is taken.
        shop.rect("wall", [90.0, 6.0, 205.0, 285.0]);
        let params = json!({ "ids": [c, r], "fit": "shapes" });
        let done = arrange(&mut shop, params);
        assert_eq!(done["placed"].as_array().unwrap().len(), 2, "{done}");
        let (c, r) = (at(&shop.s, c), at(&shop.s, r));
        assert_eq!(c.contains(r.center()), !bridged, "{done}");
    }
}

// -------------------------------------------------------------- earlier cuts

/// A big "C" was cut, and the mat is full but for its bay.
pub(crate) fn cut_cee(distance: f64) -> Shop {
    let mut shop = Shop::new(MAT);
    let ends = crate::stored_jobs::Ends::default();
    shop.s.use_transports(Box::new(ends));
    crate::earlier::values(&mut shop, 1);
    let path = cee(284.0, 284.0, 40.0);
    shop.shape("earlier", [8.0, 8.0, 284.0, 284.0], &path);
    crate::earlier::on(&mut shop.s);
    crate::earlier::cut(&mut shop.s);
    fresh(&mut shop);
    let sheet = key(&shop.s);
    earlier::set_distance(&mut shop.s, &sheet, distance).unwrap();
    shop
}

#[test]
fn a_piece_goes_into_the_bay_of_an_earlier_cut() {
    for distance_mm in [0.5, 5.0, 12.0] {
        let mut shop = cut_cee(distance_mm);
        for n in 0..3 {
            shop.rect("r", [10.0, 10.0 + f64::from(n), 80.0, 50.0]);
        }
        let boxes = arrange(&mut shop, json!({}));
        assert_eq!(boxes["placed"], json!([]), "{boxes}");
        let done = arrange(&mut shop, json!({ "fit": "shapes" }));
        assert_eq!(done["fit_used"], "shapes", "{done}");
        assert_eq!(done["more_placed"], 3, "{done}");
        keeps(&shop, 2.0);
        // From the lines as the file has them.
        let ghosts = Look::of(&shop.s).unwrap().ghosts();
        for (id, own) in cut(&shop) {
            for ring in &ghosts.rings {
                let ring = Outline {
                    loops: vec![(ring.clone(), false)],
                };
                let d = distance(&own, &ring);
                assert!(d >= distance_mm - NOISE, "{id} is {d} from a cut");
            }
        }
        // Nothing says a word of it: not the answer, not the check, not the job.
        assert_eq!(near_ids(&done), [0; 0], "{done}");
        assert_eq!(done["earlier_cuts"]["warnings"], json!([]), "{done}");
        let said = agent(&mut shop, "document.check", json!({}));
        assert_eq!(said["issues"], json!([]), "{said}");
        assert_eq!(frozen(&shop.s).earlier.said, [""; 0]);
        // In the middle of an arm it says it again.
        let one = all(&shop)[0];
        shop.run(
            "object.move",
            json!({ "ids": [one], "x_mm": 20.0, "y_mm": 20.0 }),
        );
        let said = frozen(&shop.s).earlier.said;
        assert_eq!(said.len(), 1, "{said:?}");
    }
}

/// Inside a ring that was cut there is no material any more: the check says it
/// as ever. In a bay there is some.
#[test]
fn a_piece_in_the_hole_of_an_earlier_cut_is_said() {
    for (path, said) in [
        ("M0 0H200V200H0Z".to_string(), true),
        // Open at one corner by less than the blade needs.
        ("M0 0.05V200H200V0H0.05".to_string(), true),
        (cee(200.0, 200.0, 20.0), false),
    ] {
        let mut shop = Shop::new(MAT);
        let ends = crate::stored_jobs::Ends::default();
        shop.s.use_transports(Box::new(ends));
        crate::earlier::values(&mut shop, 1);
        shop.shape("earlier", [50.0, 50.0, 200.0, 200.0], &path);
        crate::earlier::on(&mut shop.s);
        crate::earlier::cut(&mut shop.s);
        fresh(&mut shop);
        shop.rect("r", [120.0, 120.0, 40.0, 40.0]);
        crate::earlier_place::read(&mut shop.s);
        let found = earlier::around::found(&shop.s, shop.s.doc()).unwrap();
        assert_eq!(!found.too_near.is_empty(), said, "{path}");
        assert_eq!(!frozen(&shop.s).earlier.said.is_empty(), said, "{path}");
    }
}

/// The weeding box of a piece is no part of its shape. Where by shape more of
/// them come too near to an earlier cut than by boxes, it is by boxes.
#[test]
fn weeding_comes_no_nearer_than_by_boxes() {
    let mut shop = Shop::new(MAT);
    let ends = crate::stored_jobs::Ends::default();
    shop.s.use_transports(Box::new(ends));
    crate::earlier::values(&mut shop, 1);
    // There is room for a column of three to its left, or in its bay.
    let c = cee(180.0, 230.0, 20.0);
    shop.shape("earlier", [110.0, 60.0, 180.0, 230.0], &c);
    crate::earlier::on(&mut shop.s);
    crate::earlier::cut(&mut shop.s);
    fresh(&mut shop);
    for n in 0..3 {
        shop.rect("r", [6.0, 6.0 + 90.0 * f64::from(n), 88.0, 80.0]);
    }
    let without = arrange(&mut shop, json!({ "fit": "shapes" }));
    assert_eq!(without["fit_used"], "shapes", "{without}");
    undo(&mut shop);
    shop.weed(json!({ "box": true, "per_object": true, "margin_mm": 4.0, "lines": "off" }));
    let boxes = arrange(&mut shop, json!({}));
    assert_eq!(boxes["earlier_cuts"]["warnings"], json!([]), "{boxes}");
    let there = design(&shop);
    undo(&mut shop);
    let done = arrange(&mut shop, json!({ "fit": "shapes" }));
    assert_eq!(done["fit_used"], "boxes", "{done}");
    let why = done["why_boxes"].as_str().unwrap();
    assert!(
        why.contains("the weeding lines would come too near"),
        "{why}"
    );
    assert_eq!(done["shorter_mm"], 0.0, "{done}");
    assert_eq!(done["earlier_cuts"], boxes["earlier_cuts"]);
    assert!(design(&shop) == there);
}

/// What cannot be read is in no box, and no shape takes its place for free.
#[test]
fn an_earlier_cut_that_is_not_known_is_said_by_shape_too() {
    let mut shop = cut_cee(5.0);
    let there = crate::earlier::now(&shop.s).jobs[0].clone();
    let config = shop.d.config.path().to_path_buf();
    std::fs::remove_file(flatcraft_engine::outlines::path(&config, &there).unwrap()).unwrap();
    bays(&mut shop);
    let mut warnings = Vec::new();
    for fit in ["boxes", "shapes"] {
        let done = arrange(&mut shop, json!({ "fit": fit }));
        warnings.push(done["earlier_cuts"]["warnings"].clone());
        undo(&mut shop);
    }
    assert_eq!(warnings[0], warnings[1]);
    assert_ne!(warnings[0], json!([]));
}

/// The jobs that a call names count by shape too.
#[test]
fn around_goes_by_shape() {
    let mut shop = cut_cee(5.0);
    let there = crate::earlier::now(&shop.s).jobs[0].clone();
    let sheet = key(&shop.s);
    earlier::set(&mut shop.s, &sheet, false).unwrap();
    let r = shop.rect("r", [10.0, 10.0, 80.0, 50.0]);
    let params = json!({ "fit": "shapes", "around": [there] });
    let done = arrange(&mut shop, params);
    assert_eq!(done["placed"], json!([r]), "{done}");
    assert_eq!(done["fit_used"], "shapes", "{done}");
    assert_eq!(done["around"]["too_near"], json!([]), "{done}");
    assert_eq!(done["around"]["jobs"][0]["id"], json!(there), "{done}");
}

// ------------------------------------------------------------------ mirrored

/// What flips on the spot keeps the distance as it is cut.
#[test]
fn what_flips_on_the_spot_keeps_the_distance_as_it_is_cut() {
    for turning in [false, true] {
        let mut shop = Shop::new(MAT);
        for n in 0..16 {
            let x = 6.0 + 15.0 * f64::from(n);
            let w = 70.0;
            match (turning, n % 2) {
                // Between the two sides that the large one takes there is room.
                (false, 0) => shop.shape("l", [x, 6.0, w, 50.0], &ell(w, 50.0, 8.0)),
                (false, _) => shop.shape("in", [x, 90.0, 40.0, 34.0], &ell(40.0, 34.0, 8.0)),
                // With turns each takes all four sides: a kite leaves its corners.
                (true, _) => shop.shape("k", [x, 6.0, 60.0, 60.0], "M30 0L60 26 30 60 0 34Z"),
            };
        }
        shop.run("job.set_mirror", json!({ "mirror": "each_group" }));
        let params = json!({ "fit": "shapes", "allow_turning": turning });
        let done = arrange(&mut shop, params);
        assert_eq!(done["fit_used"], "shapes", "{turning}: {done}");
        keeps(&shop, 2.0);
    }
}

/// The question how to mirror is still open: any answer keeps the distance.
#[test]
fn an_open_mirror_question_counts_both_sides() {
    let mut shop = Shop::new(MAT);
    for n in 0..16 {
        let x = 6.0 + 15.0 * f64::from(n);
        match n % 2 {
            0 => shop.shape("l", [x, 6.0, 70.0, 50.0], &ell(70.0, 50.0, 8.0)),
            // Where the upright of the "L" is when it is flipped.
            _ => shop.rect("in", [x, 90.0, 56.0, 38.0]),
        };
    }
    shop.run("job.set_material", json!({ "id": "heat-transfer-vinyl" }));
    let params = json!({ "fit": "shapes", "allow_turning": false });
    let done = arrange(&mut shop, params);
    assert_eq!(done["did_not_fit"], json!([]), "{done}");
    for answer in ["each_group", "layout", "off"] {
        shop.run("job.set_mirror", json!({ "mirror": answer }));
        keeps(&shop, 2.0);
    }
}

/// A group that holds something that is not cut flips about the middle of what
/// is cut, which is not the middle of its box: then it counts by that box.
#[test]
fn what_flips_about_another_middle_keeps_the_distance_too() {
    let mut shop = Shop::new(MAT);
    for n in 0..4 {
        let x = 6.0 + 70.0 * f64::from(n);
        let l = shop.shape("l", [x, 6.0, 50.0, 50.0], &ell(50.0, 50.0, 8.0));
        let off = shop.rect("off", [x + 60.0, 6.0, 4.0, 4.0]);
        shop.run("object.set_cut", json!({ "ids": [off], "cut": false }));
        shop.run("object.group", json!({ "ids": [l, off] }));
        // It goes into the bay of the "L", and where the upright of that is
        // as it is cut.
        shop.rect("in", [x, 90.0, 40.0, 34.0]);
    }
    shop.run("job.set_mirror", json!({ "mirror": "each_group" }));
    let params = json!({ "fit": "shapes", "allow_turning": false });
    let done = arrange(&mut shop, params);
    assert_eq!(done["did_not_fit"], json!([]), "{done}");
    keeps(&shop, 2.0);
}

/// Next to earlier cuts a layout that flips as a whole stays one block.
#[test]
fn a_design_that_flips_as_one_stays_by_boxes_next_to_earlier_cuts() {
    let mut shop = crate::earlier_place::beside(&[[8.0, 8.0, 20.0, 270.0]]);
    bays(&mut shop);
    shop.run("job.set_mirror", json!({ "mirror": "layout" }));
    let boxes = arrange(&mut shop, json!({}));
    let there = design(&shop);
    undo(&mut shop);
    let done = arrange(&mut shop, json!({ "fit": "shapes" }));
    assert_eq!(done["fit_used"], "boxes", "{done}");
    assert!(done["why_boxes"].as_str().unwrap().contains("Whole layout"));
    assert_eq!(done["placed"], boxes["placed"], "{done}");
    assert!(design(&shop) == there);
}

// --------------------------------------------------------------- off the lock

/// Runs Arrange once by shape with `hook` while it packs.
fn with_hook(
    shop: &mut Shop,
    hook: impl Fn(&Mutex<flatcraft_engine::session::Session>) + Send + Sync + 'static,
    pace: Arc<Pace>,
) -> Result<Value, CommandError> {
    let (ids, rest) = (all(shop), window(shop));
    let s = Arc::new(Mutex::new(std::mem::replace(&mut shop.s, rest)));
    let weak = Arc::downgrade(&s);
    let hook = move |_: &str| hook(&weak.upgrade().unwrap());
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(hook)));
    let params = json!({ "ids": ids, "fit": "shapes", "spacing_mm": 2.0 });
    let done = unlocked::execute_stoppable(&s, "arrange.auto", params, Origin::Agent, pace);
    let mut own = s.lock().unwrap();
    own.unlocked_hook = None;
    std::mem::swap(&mut shop.s, &mut own);
    done
}

#[test]
fn others_use_the_session_while_it_packs() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let one = all(&shop)[0];
    // Once the design changes, the second try has it.
    let times = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&times);
    let nudge = move |s: &Mutex<flatcraft_engine::session::Session>, most: usize| {
        if count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < most {
            let by = json!({ "ids": [one], "dx_mm": 1.0 });
            let mut s = s.try_lock().expect("the session is free");
            s.execute("object.move", by, Origin::User).unwrap();
        }
    };
    let again = nudge.clone();
    let done = with_hook(&mut shop, move |s| again(s, 1), Arc::default()).unwrap();
    assert_eq!(done["fit_used"], "shapes", "{done}");
    assert_eq!(times.load(std::sync::atomic::Ordering::SeqCst), 2);
    keeps(&shop, 2.0);
    // Changed every time: nothing is stored over it.
    let gone = with_hook(&mut shop, move |s| nudge(s, 99), Arc::default());
    let why = gone.unwrap_err().to_string();
    assert!(why.contains("The document changed while"), "{why}");
}

#[test]
fn a_stop_moves_nothing() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let was = design(&shop);
    let pace = Arc::new(Pace::new());
    let stop = Arc::clone(&pace);
    let done = with_hook(&mut shop, move |_| stop.stop(), pace);
    match done {
        Err(CommandError::Refused(why)) => assert_eq!(why, STOPPED),
        other => panic!("{other:?}"),
    }
    assert!(design(&shop) == was);
}

/// Under the lock it works too, for a caller that holds it.
#[test]
fn it_works_in_a_session_of_ones_own() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let params = json!({ "ids": all(&shop), "fit": "shapes", "spacing_mm": 2.0 });
    let done = shop.run("arrange.auto", params.clone());
    let there = design(&shop);
    undo(&mut shop);
    let other = off_lock(&mut shop, |s| {
        unlocked::execute(s, "arrange.auto", params, Origin::Agent)
    });
    assert_eq!(other.unwrap(), done);
    assert!(design(&shop) == there);
}

// -------------------------------------------------------------------- random

/// A drawing of about `k` mm.
pub(crate) fn drawing(r: &mut Rng, k: f64) -> String {
    let t = k * r.range(0.12, 0.3);
    match r.below(6) {
        0 => ell(k, k * r.range(0.6, 1.4), t),
        1 => cee(k, k * r.range(0.8, 1.5), t),
        2 => format!("M0 0H{k}L{t} {k}Z"),
        3 => {
            let (a, b) = (k * r.range(0.3, 1.6), k * r.range(-0.4, 0.4));
            format!("M0 {t}C{a} {b} {b} {a} {k} {k}Q{t} {k} 0 {t}Z")
        }
        4 => format!("M0 0H{k}V{t}H0Z M{} {k}h{t}v{t}h-{t}Z", k / 2.0),
        _ => {
            let point = |r: &mut Rng| format!("{} {}", r.range(0.0, k), r.range(0.0, k));
            let points: Vec<String> = (0..5).map(|_| point(r)).collect();
            format!("M{}Z", points.join("L"))
        }
    }
}

/// Whatever is on the mat keeps the distance as it is cut, by boxes and by
/// shape, and by shape it is never longer.
#[test]
fn random_drawings_keep_the_distance_both_ways() {
    let mut by_shape = 0;
    for seed in 0..12 {
        let r = &mut Rng(seed);
        let mut shop = Shop::new(MAT);
        for n in 0..5 + r.below(5) {
            let k = r.range(12.0, 60.0);
            let path = drawing(r, k);
            let at = [6.0 + 20.0 * n as f64, 6.0, k, k];
            let id = shop.shape("d", at, &path);
            if r.below(3) == 0 {
                let deg = r.range(0.0, 360.0);
                let turn = json!({ "ids": [id], "degrees": deg });
                shop.run("object.rotate", turn);
            }
        }
        let ids = all(&shop);
        if r.below(2) == 0 {
            shop.run("object.group", json!({ "ids": ids[..2] }));
        }
        // It stays, and the others go around it.
        let k = r.range(30.0, 90.0);
        shop.shape("stays", [k, k, 90.0, 80.0], &cee(90.0, 80.0, 9.0));
        if r.below(3) == 0 {
            shop.run("job.set_mirror", json!({ "mirror": "each_group" }));
        }
        let (spacing, turning) = (r.range(0.0, 6.0), r.below(2) == 0);
        let mut bottoms = Vec::new();
        for fit in ["boxes", "shapes"] {
            let done = arrange(
                &mut shop,
                json!({ "ids": ids, "fit": fit, "spacing_mm": spacing, "allow_turning": turning }),
            );
            assert_eq!(done["did_not_fit"], json!([]), "{seed}: {done}");
            keeps_by_group(&shop, spacing);
            let own = ids.iter().map(|id| at(&shop.s, *id).y1);
            bottoms.push(own.fold(0.0, f64::max));
            by_shape += usize::from(done["fit_used"] == "shapes");
            undo(&mut shop);
        }
        assert!(bottoms[1] <= bottoms[0] + 1e-6, "{seed}: {bottoms:?}");
    }
    assert!(by_shape > 3, "{by_shape} by shape");
}
