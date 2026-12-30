//! Auto-arrange groups by shape: what they give, that a settled group stays,
//! and what is saved.

use flatcraft_core::auto_arrange::{AutoArrange, Fit};
use flatcraft_core::document::ObjectId;
use kurbo::Rect;
use serde_json::{Value, json};

use crate::by_shape::{
    all, arrange, bays, bottom, cee, cut, cut_cee, design, drawing, ell, keeps, undo,
};
use crate::common::run;
use crate::cut_list_sheet::Shop;
use crate::earlier::MAT;
use crate::earlier_place::at;
use crate::shape_pack::Rng;

/// The answer of `id`, or the refusal as text.
fn refused(shop: &mut Shop, id: &str, params: Value) -> String {
    use flatcraft_engine::session::Origin;
    let done = shop.s.execute(id, params, Origin::Agent);
    done.expect_err(id).to_string()
}

pub(crate) fn frame(b: Rect) -> Value {
    json!({ "x": b.x0, "y": b.y0, "w": b.width(), "h": b.height() })
}

/// A group of `ids` by shape, 2 mm apart, with what `params` says.
pub(crate) fn group(shop: &mut Shop, ids: &[u64], params: Value) -> Value {
    let mut full = json!({ "ids": ids, "spacing_mm": 2.0, "fit": "shapes" });
    for (key, value) in params.as_object().unwrap() {
        full[key] = value.clone();
    }
    shop.run("group.auto_arrange", full)
}

pub(crate) fn settings(shop: &Shop, g: &Value) -> AutoArrange {
    let doc = &shop.s.doc().document;
    let node = doc.group_node(ObjectId(g["group_id"].as_u64().unwrap()));
    node.unwrap().auto_arrange.clone().unwrap()
}

/// What `document.state` says of the only group.
fn state(shop: &mut Shop) -> Value {
    shop.run("document.state", json!({}))["groups"][0].clone()
}

fn turns(shop: &Shop) -> Vec<f64> {
    let doc = &shop.s.doc().document;
    doc.objects
        .iter()
        .map(|o| o.transform.rotation_deg)
        .collect()
}

/// Sets what is set already: the group arranges, and nothing may change.
#[track_caller]
pub(crate) fn stays(shop: &mut Shop, g: &Value) {
    let (was, steps) = (design(shop), shop.s.doc().undo.undo_len());
    let again = json!({ "group_id": g["group_id"], "fit": "shapes" });
    shop.run("group.set_auto_arrange", again);
    assert!(design(shop) == was);
    assert_eq!(shop.s.doc().undo.undo_len(), steps);
}

pub(crate) const FRAME: Rect = Rect::new(10.0, 10.0, 290.0, 290.0);

#[test]
fn a_group_goes_by_shape_and_says_so() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let ids = all(&shop);
    let boxes = group(
        &mut shop,
        &ids,
        json!({ "frame": frame(FRAME), "fit": "boxes" }),
    );
    assert!(boxes.get("fit_used").is_none(), "{boxes}");
    assert_eq!(state(&mut shop)["auto_arrange"]["fit"], "boxes");
    let by_boxes = design(&shop);
    undo(&mut shop);
    // Who says nothing gets the boxes.
    let plain = json!({ "ids": ids, "spacing_mm": 2.0, "frame": frame(FRAME) });
    assert_eq!(
        shop.run("group.auto_arrange", plain)["places"],
        boxes["places"]
    );
    assert!(design(&shop) == by_boxes);
    undo(&mut shop);

    let g = group(&mut shop, &ids, json!({ "frame": frame(FRAME) }));
    assert_eq!(g["fit_used"], "shapes", "{g}");
    assert!(g["shorter_mm"].as_f64().unwrap() > 10.0, "{g}");
    assert_eq!(g["overflow"], json!([]), "{g}");
    assert_eq!(
        (&g["kept_places"], &g["frame_made_longer"]),
        (&json!(false), &json!(false))
    );
    for p in g["places"].as_array().unwrap() {
        let deg = p["turn_deg"].as_f64().unwrap();
        assert_eq!(p["turned"], json!(deg != 0.0), "{p}");
    }
    keeps(&shop, 2.0);
    let said = state(&mut shop)["auto_arrange"].clone();
    assert_eq!(
        (&said["fit"], &said["fit_used"]),
        (&json!("shapes"), &json!("shapes"))
    );
    assert!(said.get("why_boxes").is_none(), "{said}");
    stays(&mut shop, &g);

    // Back to the boxes it is the same as if it never was by shape.
    let back = json!({ "group_id": g["group_id"], "fit": "boxes" });
    shop.run("group.set_auto_arrange", back);
    let a = settings(&shop, &g);
    assert!(a.turned_180.is_empty() && a.turned_270.is_empty() && a.fit == Fit::Boxes);
    let places = |shop: &Shop| ids.iter().map(|id| at(&shop.s, *id)).collect::<Vec<_>>();
    let there = places(&shop);
    undo(&mut shop);
    undo(&mut shop);
    group(
        &mut shop,
        &ids,
        json!({ "frame": frame(FRAME), "fit": "boxes" }),
    );
    for (a, b) in there.iter().zip(places(&shop)) {
        assert!((a.origin() - b.origin()).hypot() < 1e-6, "{a:?} {b:?}");
    }
}

/// Four "L"s of which two make a block, each with an angle of its own.
fn blocks(shop: &mut Shop) -> Vec<u64> {
    let mut ids = Vec::new();
    for n in 0..8 {
        let x = 10.0 + 30.0 * f64::from(n);
        let (w, h) = (40.0 + f64::from(n % 4), 60.0);
        ids.push(shop.shape("l", [x, 20.0, w, h], &ell(w, h, 12.0)));
    }
    for (n, id) in ids.iter().enumerate() {
        let deg = [0.0, 0.1, 33.3, 359.9][n % 4];
        shop.run("object.rotate", json!({ "ids": [id], "degrees": deg }));
    }
    ids
}

#[test]
fn half_turns_come_back_exactly() {
    let mut seen = [0, 0];
    let hows = ["leave", "no_turning", "grid", "undo", "ungroup"];
    for (how, width) in hows.iter().flat_map(|h| [(*h, 100.0), (*h, 150.0)]) {
        let mut shop = Shop::new(MAT);
        let ids = blocks(&mut shop);
        let was = turns(&shop);
        let narrow = Rect::new(10.0, 10.0, 10.0 + width, 290.0);
        let g = group(&mut shop, &ids, json!({ "frame": frame(narrow) }));
        assert_eq!(g["fit_used"], "shapes", "{g}");
        let a = settings(&shop, &g);
        seen[0] += a.turned_180.len();
        seen[1] += a.turned_270.len();
        keeps(&shop, 2.0);
        stays(&mut shop, &g);
        let g = &g["group_id"];
        match how {
            "leave" => {
                for id in &ids[..7] {
                    let out = json!({ "ids": [id], "group_id": null });
                    shop.run("object.move_to_group", out);
                }
                shop.run("object.ungroup", json!({ "ids": [g] }));
            }
            "no_turning" => {
                let off = json!({ "group_id": g, "allow_turning": false });
                shop.run("group.set_auto_arrange", off);
            }
            "grid" => {
                let grid = json!({ "group_id": g, "layout": "grid" });
                let said = shop.run("group.set_auto_arrange", grid);
                assert_eq!(said["fit_used"], "boxes", "{said}");
                assert!(
                    said["why_boxes"]
                        .as_str()
                        .unwrap()
                        .contains("Only Pack tight")
                );
            }
            "undo" => undo(&mut shop),
            _ => {
                shop.run("object.ungroup", json!({ "ids": [g] }));
            }
        }
        assert_eq!(turns(&shop), was, "{how} {width}");
    }
    assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
}

/// 143 keeps its places at 2 mm, and four of them need a longer frame at 5 mm.
const SEEDS: std::ops::Range<u64> = 141..152;

/// Random drawings arranged once by shape, then made a group without a frame:
/// nothing falls out, whatever the spacing, and the group stays as it is.
#[test]
fn nothing_falls_out_of_a_new_group() {
    let (mut kept, mut longer) = (0, 0);
    for seed in SEEDS {
        let r = &mut Rng(seed);
        let mut shop = Shop::new(MAT);
        for n in 0..8 + r.below(12) {
            let k = r.range(12.0, 60.0);
            let path = drawing(r, k);
            shop.shape("d", [6.0 + 10.0 * n as f64, 6.0, k, k], &path);
        }
        let ids = all(&shop);
        let once = arrange(&mut shop, json!({ "fit": "shapes" }));
        if once["did_not_fit"] != json!([]) {
            continue;
        }
        let was: Vec<Rect> = ids.iter().map(|id| at(&shop.s, *id)).collect();
        for spacing in [2.0, 5.0] {
            let g = group(&mut shop, &ids, json!({ "spacing_mm": spacing }));
            assert_eq!(g["overflow"], json!([]), "{seed} {spacing}: {g}");
            if g["kept_places"] == json!(true) {
                kept += 1;
                let now: Vec<Rect> = ids.iter().map(|id| at(&shop.s, *id)).collect();
                assert_eq!(now, was, "{seed}");
            }
            longer += usize::from(g["frame_made_longer"] == json!(true));
            let f = settings(&shop, &g).frame.inflate(0.003, 0.003);
            let ends = ids.iter().map(|id| at(&shop.s, *id).y1);
            let ends = ends.fold(f64::MIN, f64::max);
            // As long as its pieces needed with all the room there is. In the
            // shorter frame they may lie a little better.
            if g["frame_made_longer"] == json!(true) && g["fit_used"] == "shapes" {
                assert!(f.y1 < ends + 5.0, "{seed} {spacing}: {f:?}, {ends}");
            }
            for id in &ids {
                let b = at(&shop.s, *id);
                assert!(f.union(b) == f, "{seed} {spacing}: {b:?} in {f:?}");
            }
            // The longer frame may end under the mat, which the job says.
            if at_most(&shop, 299.0) {
                keeps(&shop, spacing);
            }
            stays(&mut shop, &g);
            // As a whole it goes along, and comes to rest the same way.
            shop.run(
                "object.move",
                json!({ "ids": [g["group_id"]], "dx_mm": 0.1, "dy_mm": 0.7 }),
            );
            stays(&mut shop, &g);
            undo(&mut shop);
            undo(&mut shop);
        }
    }
    assert!(kept > 0 && longer > 0, "{kept} kept, {longer} longer");
}

fn at_most(shop: &Shop, y: f64) -> bool {
    all(shop).iter().all(|id| at(&shop.s, *id).y1 < y)
}

#[test]
fn a_saved_group_opens_and_stays() {
    let mut shop = Shop::new(MAT);
    let ids = blocks(&mut shop);
    let narrow = Rect::new(10.0, 10.0, 130.0, 290.0);
    let g = group(&mut shop, &ids, json!({ "frame": frame(narrow) }));
    let path = shop.d.out.path().join("by-shape.flatcraft");
    let save = json!({ "path": path });
    let version = || {
        let (doc, _) = flatcraft_core::project::load_report(&path).unwrap();
        doc.format_version
    };
    let (a, was) = (settings(&shop, &g), turns(&shop));
    assert!(!a.turned_180.is_empty() || !a.turned_270.is_empty());
    shop.run("project.save", save.clone());
    assert_eq!(version(), 2);
    let out = shop.run("project.open", save.clone());
    assert_eq!(out["warnings"], json!([]));
    assert_eq!((settings(&shop, &g), turns(&shop)), (a.clone(), was));
    stays(&mut shop, &g);
    // Changed, undone and saved again.
    let there = design(&shop);
    shop.run("object.scale", json!({ "ids": [ids[0]], "factor": 0.5 }));
    keeps(&shop, 2.0);
    assert!(design(&shop) != there);
    undo(&mut shop);
    assert!(design(&shop) == there);
    stays(&mut shop, &g);
    shop.run("project.save", save.clone());
    assert_eq!(version(), 2);
    // By boxes an older FlatCraft reads it.
    let boxes = json!({ "group_id": g["group_id"], "fit": "boxes" });
    shop.run("group.set_auto_arrange", boxes);
    shop.run("project.save", save);
    assert_eq!(version(), 1);
}

/// Gears that are all different, far too many to pack by shape 100 mm apart.
pub(crate) fn gears(shop: &mut Shop) -> Vec<u64> {
    let gear = |n: u32| {
        let k = 20.0 + 0.2 * f64::from(n);
        let points = (0..200).map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 200.0;
            let r = k / 2.0 - 0.6 * f64::from(i % 2);
            format!("{:.4} {:.4}", k / 2.0 + r * a.cos(), k / 2.0 + r * a.sin())
        });
        let path = format!("M{}Z", points.collect::<Vec<_>>().join("L"));
        shop.shape("gear", [10.0, 10.0, k, k], &path)
    };
    (0..70).map(gear).collect()
}

/// So many points that not even one pass ends: by boxes, and it says so.
#[test]
fn a_group_that_is_too_large_is_by_boxes_and_says_so() {
    let mut shop = Shop::new(MAT);
    let ids = gears(&mut shop);
    let g = group(
        &mut shop,
        &ids,
        json!({ "frame": frame(FRAME), "spacing_mm": 100.0 }),
    );
    assert_eq!(g["fit_used"], "boxes", "{}", g["why_boxes"]);
    assert!(g["why_boxes"].as_str().unwrap().contains("too many shapes"));
    let said = state(&mut shop)["auto_arrange"].clone();
    assert_eq!(
        (&said["fit"], &said["fit_used"]),
        (&json!("shapes"), &json!("boxes"))
    );
    assert_eq!(said["why_boxes"], g["why_boxes"]);
    stays(&mut shop, &g);
    undo(&mut shop);
    let boxes = group(
        &mut shop,
        &ids,
        json!({ "frame": frame(FRAME), "spacing_mm": 100.0, "fit": "boxes" }),
    );
    let places = |g: &Value| {
        let own = g["places"].as_array().unwrap().iter();
        own.map(|p| (p["id"].clone(), p["bounds_mm"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(places(&g), places(&boxes));
}

#[test]
fn it_goes_into_the_bay_of_an_object_that_stays() {
    let mut shop = Shop::new(MAT);
    let c = shop.shape("c", [10.0, 10.0, 280.0, 280.0], &cee(280.0, 280.0, 40.0));
    let r = shop.rect("r", [5.0, 5.0, 100.0, 60.0]);
    let whole = json!({ "frame": frame(FRAME) });
    let boxes = json!({ "frame": frame(FRAME), "fit": "boxes" });
    assert_eq!(group(&mut shop, &[r], boxes)["overflow"], json!([r]));
    undo(&mut shop);
    let g = group(&mut shop, &[r], whole);
    assert_eq!(
        (&g["overflow"], &g["more_placed"]),
        (&json!([]), &json!(1)),
        "{g}"
    );
    keeps(&shop, 2.0);
    // The same box with its bay on the other side: the group has to see it.
    let before = at(&shop.s, r);
    assert!(before.x0 > 50.0, "{before:?}");
    shop.run("object.mirror", json!({ "ids": [c], "axis": "horizontal" }));
    assert_eq!(settings(&shop, &g).overflow, []);
    assert!(at(&shop.s, r).x0 < before.x0 - 10.0, "{:?}", at(&shop.s, r));
    keeps(&shop, 2.0);
    undo(&mut shop);
    // Cut the other way round the bay is elsewhere, so only its box counts.
    shop.run("job.set_mirror", json!({ "mirror": "each_group" }));
    assert_eq!(settings(&shop, &g).overflow, [ObjectId(r)]);
    undo(&mut shop);
    assert_eq!(at(&shop.s, r), before);
    // Around the others or not, it is still by shape.
    let off = json!({ "group_id": g["group_id"], "around_others": false });
    let off = shop.run("group.set_auto_arrange", off);
    assert_eq!(off["overflow"], json!([]), "{off}");
}

#[test]
fn it_goes_into_the_bay_of_an_earlier_cut() {
    let mut shop = cut_cee(5.0);
    let r = shop.rect("r", [10.0, 10.0, 80.0, 50.0]);
    crate::earlier_place::read(&mut shop.s);
    let g = group(&mut shop, &[r], json!({ "frame": frame(FRAME) }));
    assert_eq!(
        (&g["overflow"], &g["fit_used"]),
        (&json!([]), &json!("shapes")),
        "{g}"
    );
    // The arms are 40 mm wide and begin at 8.
    let b = at(&shop.s, r);
    assert!(b.x0 >= 53.0 - 1e-3 && b.y0 >= 53.0 - 1e-3, "{b:?}");
    let said = shop.run("document.check", json!({}));
    assert_eq!(said["issues"], json!([]), "{said}");
    stays(&mut shop, &g);
}

#[test]
fn copies_stay_by_boxes_and_say_what_to_do() {
    let mut shop = Shop::new(MAT);
    let l = shop.shape("l", [10.0, 10.0, 30.0, 40.0], &ell(30.0, 40.0, 8.0));
    let make = json!({ "id": l, "frame": frame(FRAME), "count": 4, "fit": "shapes" });
    let why = refused(&mut shop, "group.auto_copy", make);
    assert!(
        why.contains("group.make_plain") && why.contains("by boxes"),
        "{why}"
    );
    let make = json!({ "id": l, "frame": frame(FRAME), "count": 4, "fit": "boxes" });
    let g = shop.run("group.auto_copy", make)["group_id"].clone();
    let was = design(&shop);
    let set = json!({ "group_id": g, "fit": "shapes" });
    assert_eq!(refused(&mut shop, "group.set_auto_copy", set), why);
    assert!(design(&shop) == was);
    let said = state(&mut shop);
    assert!(said["auto_copy"].get("fit").is_none(), "{said}");
}

/// A copy of the group knows the turns of its own units.
#[test]
fn a_copied_group_keeps_the_turns() {
    for paste in [false, true] {
        let mut shop = Shop::new(MAT);
        let ids = blocks(&mut shop);
        let was = turns(&shop);
        let narrow = Rect::new(10.0, 10.0, 130.0, 290.0);
        let g = group(&mut shop, &ids, json!({ "frame": frame(narrow) }));
        let own = settings(&shop, &g);
        if paste {
            shop.run("object.copy", json!({ "ids": [g["group_id"]] }));
            shop.run("object.paste", json!({}));
        } else {
            shop.run(
                "object.duplicate",
                json!({ "ids": [g["group_id"]], "count": 1 }),
            );
        }
        let doc = &shop.s.doc().document;
        let copy = doc.groups.iter().find(|n| json!(n.id.0) != g["group_id"]);
        let copy = copy.unwrap();
        let a = copy.auto_arrange.clone().unwrap();
        assert_eq!(a.fit, Fit::Shapes);
        assert_eq!(a.turned_180.len(), own.turned_180.len());
        assert_eq!(a.turned_270.len(), own.turned_270.len());
        assert!(!a.turned_180.is_empty() || !a.turned_270.is_empty());
        let copy = copy.id.0;
        let off = json!({ "group_id": copy, "allow_turning": false });
        run(&mut shop.s, "group.set_auto_arrange", off);
        let now = turns(&shop);
        assert_eq!(now[now.len() - was.len()..], was, "{paste}");
    }
}

/// On a grid nothing is by shape, so an older FlatCraft reads the project, and
/// the choice is still there when it is packed again.
#[test]
fn shapes_on_a_grid_need_no_newer_file() {
    let mut shop = Shop::new(MAT);
    let ids = blocks(&mut shop);
    let on_grid = json!({ "frame": frame(FRAME), "layout": "grid" });
    let g = group(&mut shop, &ids, on_grid);
    let path = shop.d.out.path().join("grid.flatcraft");
    let save = json!({ "path": path });
    let version = |shop: &mut Shop| {
        shop.run("project.save", save.clone());
        shop.run("project.open", save.clone());
        assert_eq!(settings(shop, &g).fit, Fit::Shapes);
        let (doc, _) = flatcraft_core::project::load_report(&path).unwrap();
        doc.format_version
    };
    assert_eq!(version(&mut shop), 1);
    let pack = json!({ "group_id": g["group_id"], "layout": "pack" });
    shop.run("group.set_auto_arrange", pack);
    assert_eq!(version(&mut shop), 2);
}

/// By shape all go into the bay of an earlier cut. Its weeding lines would come
/// too near there, so it is by boxes, and those need a longer frame.
#[test]
fn nothing_falls_out_when_it_goes_back_to_boxes() {
    let mut shop = Shop::new(MAT);
    let ends = crate::stored_jobs::Ends::default();
    shop.s.use_transports(Box::new(ends));
    crate::earlier::values(&mut shop, 1);
    let c = cee(180.0, 230.0, 20.0);
    shop.shape("earlier", [110.0, 60.0, 180.0, 230.0], &c);
    crate::earlier::on(&mut shop.s);
    crate::earlier::cut(&mut shop.s);
    crate::earlier_place::fresh(&mut shop);
    // The box of all three has room for two beside the "C".
    for [x, y] in [[6.0, 6.0], [150.0, 85.0], [180.0, 110.0]] {
        shop.rect("r", [x, y, 88.0, 80.0]);
    }
    let ids = all(&shop);
    let weed = json!({ "box": true, "per_object": true, "margin_mm": 4.0, "lines": "off" });
    for near in [false, true] {
        if near {
            shop.weed(weed.clone());
        }
        crate::earlier_place::read(&mut shop.s);
        let g = group(&mut shop, &ids, json!({}));
        assert_eq!(g["overflow"], json!([]), "{near}: {g}");
        assert_eq!(g["frame_made_longer"], json!(near), "{g}");
        if near {
            let why = g["why_boxes"].as_str().unwrap();
            assert!(why.contains("too near to an earlier cut"), "{why}");
        }
        let f = settings(&shop, &g).frame.inflate(0.003, 0.003);
        for id in &ids {
            let b = at(&shop.s, *id);
            assert!(f.union(b) == f, "{near}: {b:?} in {f:?}");
        }
        stays(&mut shop, &g);
        undo(&mut shop);
    }
}

/// Every unit keeps the distance as it is cut, whatever changes.
#[test]
fn it_keeps_the_distance_after_every_change() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let ids = all(&shop);
    let g = group(&mut shop, &ids, json!({ "frame": frame(FRAME) }));
    for spacing in [0.0, 0.3, 7.0, 100.0] {
        let set = json!({ "group_id": g["group_id"], "spacing_mm": spacing });
        let set = shop.run("group.set_auto_arrange", set);
        let left: Vec<u64> = serde_json::from_value(set["overflow"].clone()).unwrap();
        // What waits under the frame is not cut.
        assert_eq!(cut(&shop).len(), ids.len() - left.len(), "{set}");
        keeps(&shop, spacing);
        stays(&mut shop, &g);
    }
}

/// By shape is measured against the places the group has by boxes, and the
/// answer says how much shorter it is than those.
#[test]
fn a_group_is_never_longer_than_by_boxes() {
    let mut r = Rng(11);
    let mut by_shape = 0;
    for _ in 0..30 {
        let mut shop = Shop::new(MAT);
        // Alike and not: packing by boxes breaks a tie another way when a size
        // is off by a hair.
        let k = r.range(40.0, 80.0);
        for n in 0..8 {
            let x = 6.0 + 20.0 * f64::from(n);
            match n % 2 {
                0 => shop.shape("c", [x, 6.0, k, 0.7 * k], &cee(k, 0.7 * k, 6.0)),
                _ => shop.rect("r", [x, 150.0, 0.7 * k, 0.4 * k]),
            };
        }
        let ids = all(&shop);
        let turning = json!(r.below(2) == 0);
        let with =
            |fit: &str| json!({ "frame": frame(FRAME), "fit": fit, "allow_turning": turning });
        group(&mut shop, &ids, with("boxes"));
        let boxes = bottom(&shop);
        undo(&mut shop);
        let g = group(&mut shop, &ids, with("shapes"));
        assert_eq!(g["overflow"], json!([]), "{g}");
        let shorter = boxes - bottom(&shop);
        assert!(shorter > -1e-6, "{k}: {shorter}");
        assert!(
            (g["shorter_mm"].as_f64().unwrap() - shorter).abs() < 0.1,
            "{k}: {shorter} {g}"
        );
        by_shape += usize::from(g["fit_used"] == "shapes");
    }
    assert!(by_shape > 5, "{by_shape}");
}
