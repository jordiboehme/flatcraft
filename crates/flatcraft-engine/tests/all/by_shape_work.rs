//! What groups by shape cost while the design changes. It is counted, never
//! timed: how often a group is planned and packed, and with how much work.

use flatcraft_core::document::ObjectId;
use flatcraft_engine::by_shape::Took;
use flatcraft_engine::session::Origin;
use kurbo::Rect;
use serde_json::{Value, json};

use crate::by_shape::{all, bays, cee, cut_cee, design, drawing, keeps, undo};
use crate::by_shape_groups::{FRAME, frame, gears, group, settings, stays};
use crate::common::{own_type, run};
use crate::cut_list_sheet::Shop;
use crate::earlier::MAT;
use crate::earlier_place::at;
use crate::shape_pack::Rng;

/// What one command may do for a group.
const MOST: u64 = 40_000_000;

/// What `change` took.
fn took<T>(shop: &mut Shop, change: impl FnOnce(&mut Shop) -> T) -> (Took, T) {
    let was = shop.s.shape_work();
    let done = change(shop);
    let now = shop.s.shape_work();
    let took = Took {
        plans: now.plans - was.plans,
        packs: now.packs - was.packs,
        work: now.work - was.work,
    };
    (took, done)
}

/// How often `change` packed a group by shape.
fn packs<T>(shop: &mut Shop, change: impl FnOnce(&mut Shop) -> T) -> usize {
    took(shop, change).0.packs
}

/// A group by shape, and a wall in its frame.
pub(crate) fn with_wall() -> (Shop, Value, u64) {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let ids = all(&shop);
    let wall = shop.rect("wall", [100.0, 90.0, 40.0, 40.0]);
    let own = frame(Rect::new(10.0, 10.0, 260.0, 230.0));
    let g = group(&mut shop, &ids, json!({ "frame": own }));
    assert_eq!(g["fit_used"], "shapes", "{g}");
    (shop, g, wall)
}

fn places(shop: &Shop) -> Vec<Rect> {
    all(shop).iter().map(|id| at(&shop.s, *id)).collect()
}

// ------------------------------------------------------------ too much work

/// One limit for the whole command, and what was too much once is not tried
/// again until the group is smaller, also in the next session.
#[test]
fn a_group_that_is_too_large_is_tried_once() {
    let mut shop = Shop::new(MAT);
    let ids = gears(&mut shop);
    let (first, g) = took(&mut shop, |shop| {
        group(shop, &ids, json!({ "spacing_mm": 100.0 }))
    });
    assert_eq!(g["fit_used"], "boxes", "{}", g["why_boxes"]);
    assert_eq!(g["overflow"], json!([]));
    // Once with the whole limit to find a frame, then not again.
    assert_eq!(first.packs, 1, "{first:?}");
    assert!(first.work <= MOST + MOST / 2, "{first:?}");
    let g = &g["group_id"];

    let set = |key: &str, value: Value| {
        let mut p = json!({ "group_id": g });
        p[key] = value;
        p
    };
    let changes = |shop: &mut Shop| {
        let f = settings(shop, &json!({ "group_id": g })).frame;
        let beside = [f.x1 + 1.0, f.y0, 10.0, 10.0];
        let wall = packs(shop, |shop| shop.rect("wall", beside));
        let gap = set("spacing_mm", json!(100.0));
        let same = packs(shop, |shop| shop.run("group.set_auto_arrange", gap));
        let larger = json!({ "ids": [ids[3]], "factor": 1.5 });
        let larger = packs(shop, |shop| shop.run("object.scale", larger));
        [wall, same, larger]
    };
    assert_eq!(changes(&mut shop), [0; 3]);
    let path = shop.d.out.path().join("large.flatcraft");
    shop.run("project.save", json!({ "path": path }));
    let mut again = Shop::new(MAT);
    let open = json!({ "path": path });
    assert_eq!(packs(&mut again, |shop| shop.run("project.open", open)), 0);
    assert_eq!(changes(&mut again), [0; 3]);
    // With less spacing, with no turns to try or in a wider frame there is less
    // to do, so it is tried again. The other way round it is not.
    let f = settings(&again, &json!({ "group_id": g })).frame;
    let wide = |by: f64| json!(frame(Rect::new(f.x0, f.y0, f.x1 + by, f.y1)));
    for (key, value, tried) in [
        ("spacing_mm", json!(99.0), 1),
        ("spacing_mm", json!(100.0), 0),
        ("allow_turning", json!(false), 1),
        ("allow_turning", json!(true), 0),
        ("frame", wide(-5.0), 0),
        ("frame", wide(5.0), 1),
    ] {
        let params = set(key, value);
        let change = |shop: &mut Shop| shop.run("group.set_auto_arrange", params.clone());
        assert_eq!(packs(&mut again, change), tried, "{params}");
    }

    // With a few of them it is tried again.
    let gone = json!({ "ids": ids[8..] });
    assert_eq!(packs(&mut shop, |shop| shop.run("object.delete", gone)), 1);
    let near = set("spacing_mm", json!(2.0));
    let done = shop.run("group.set_auto_arrange", near);
    let why = done["why_boxes"].as_str().unwrap_or_default();
    assert!(!why.contains("too many shapes"), "{done}");
}

/// The frame of a new group is found with one limit and filled with another: as
/// many small pieces as fit into one limit go by shape, and the frame ends where
/// they end.
#[test]
fn many_small_pieces_without_a_frame_go_by_shape() {
    for (n, spacing) in [(90, 5.0), (120, 2.0), (120, 5.0), (150, 5.0)] {
        let r = &mut Rng(77);
        let mut shop = Shop::new(MAT);
        for i in 0..n {
            let k = r.range(8.0, 30.0);
            let path = drawing(r, k);
            let (x, y) = (6.0 + 1.5 * f64::from(i), 6.0 + 3.0 * f64::from(i % 7));
            shop.shape("d", [x, y, k, k], &path);
        }
        let ids = all(&shop);
        let (made, g) = took(&mut shop, |shop| {
            group(shop, &ids, json!({ "spacing_mm": spacing }))
        });
        let what = format!("{n} at {spacing}: {made:?}");
        assert_eq!(g["fit_used"], "shapes", "{what} {}", g["why_boxes"]);
        assert_eq!(g["overflow"], json!([]), "{what}");
        assert!(made.packs <= 2, "{what}");
        // And one look at how they lie now, a quarter of a limit at most.
        assert!(made.work <= 2 * (MOST + MOST / 50) + MOST / 4, "{what}");
        let a = settings(&shop, &g);
        assert_eq!(a.too_much, None, "{what}");
        let ends = places(&shop).iter().map(|b| b.y1).fold(f64::MIN, f64::max);
        // The packer looks for places on cells of 0.5 mm, then pushes the piece
        // up, here by less than two of them.
        let more = a.frame.y1 - ends;
        assert!((-0.01..=1.01).contains(&more), "{what}: {more}");
        assert_eq!(packs(&mut shop, |shop| stays(shop, &g)), 0, "{what}");
        let path = shop.d.out.path().join("many.flatcraft");
        shop.run("project.save", json!({ "path": path }));
        let mut again = Shop::new(MAT);
        again.run("project.open", json!({ "path": path }));
        stays(&mut again, &g);
    }
}

// ------------------------------------------------------- packed once, or not

#[test]
fn a_change_packs_a_group_once() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let ids = all(&shop);
    let whole = json!({ "frame": frame(FRAME) });
    let (made, g) = took(&mut shop, |shop| group(shop, &ids, whole));
    assert_eq!(made.packs, 1, "{made:?}");
    assert!(made.work > 0 && made.work < MOST, "{made:?}");
    let typed = json!({ "group_id": g["group_id"], "spacing_mm": 3.5 });
    let typed = |shop: &mut Shop| shop.run("group.set_auto_arrange", typed);
    assert_eq!(packs(&mut shop, typed), 1);
    // What is as it was is not packed again.
    assert_eq!(packs(&mut shop, |shop| stays(shop, &g)), 0);
    assert_eq!(packs(&mut shop, undo), 0);
    assert_eq!(packs(&mut shop, |shop| stays(shop, &g)), 0);
}

/// Wherever it lies it is the same group: that is what the grid is for. With
/// the last bits of the places every step would pack it again.
#[test]
fn a_group_that_moves_as_a_whole_is_not_packed_again() {
    let (mut shop, g, wall) = with_wall();
    shop.run("object.delete", json!({ "ids": [wall] }));
    stays(&mut shop, &g);
    for (dx, dy) in [(0.1, 0.7), (1.0 / 3.0, 0.0), (-7.77, 11.13)] {
        let there = json!({ "ids": [g["group_id"]], "dx_mm": dx, "dy_mm": dy });
        let moved = packs(&mut shop, |shop| shop.run("object.move", there));
        assert_eq!(moved, 0, "{dx} {dy}");
    }
}

#[test]
fn what_the_places_do_not_depend_on_plans_nothing() {
    let (mut shop, g, _) = with_wall();
    let was = design(&shop).len();
    for (id, params) in [
        ("steps.set", json!({ "id": 1, "speed": 3 })),
        ("steps.set", json!({ "id": 1, "force": 7 })),
        ("steps.set", json!({ "id": 1, "note": "slowly" })),
        ("steps.add", json!({ "tool": "pen" })),
    ] {
        let (took, _) = took(&mut shop, |shop| shop.run(id, params.clone()));
        assert_eq!(took, Took::default(), "{id} {params}");
    }
    assert!(design(&shop).len() > was);
    // How it is flipped is one of the things they do depend on.
    let flip = json!({ "mirror": "each_group" });
    let (took, _) = took(&mut shop, |shop| shop.run("job.set_mirror", flip));
    assert!(took.plans > 0, "{took:?}");
    stays(&mut shop, &g);
}

#[test]
fn a_second_session_packs_only_what_changes() {
    let (mut shop, g, wall) = with_wall();
    let path = shop.d.out.path().join("by-shape.flatcraft");
    let file = json!({ "path": path });
    shop.run("project.save", file.clone());
    let mut again = Shop::new(MAT);
    let open = |shop: &mut Shop| shop.run("project.open", file);
    assert_eq!(took(&mut again, open).0, Took::default());
    let was = places(&again);
    let slow = json!({ "id": 1, "speed": 3 });
    let slow = |shop: &mut Shop| shop.run("steps.set", slow);
    assert_eq!(took(&mut again, slow).0, Took::default());
    let near = json!({ "ids": [wall], "dx_mm": 0.0, "dy_mm": 1.0 });
    let near = |shop: &mut Shop| shop.run("object.move", near);
    assert_eq!(packs(&mut again, near), 1);
    undo(&mut again);
    assert_eq!(places(&again), was);
    stays(&mut again, &g);
}

/// What is remembered is what packing it again gives, to the last bit.
#[test]
fn a_fresh_session_gives_the_same_places() {
    let build = |twice: bool| {
        let mut shop = Shop::new(MAT);
        bays(&mut shop);
        let ids = all(&shop);
        let whole = json!({ "frame": frame(FRAME) });
        if twice {
            group(&mut shop, &ids, whole.clone());
            undo(&mut shop);
        }
        let (took, _) = took(&mut shop, |shop| group(shop, &ids, whole));
        assert_eq!(took.packs, usize::from(!twice), "{took:?}");
        let bits = |b: Rect| [b.x0, b.y0, b.x1, b.y1].map(f64::to_bits);
        places(&shop).into_iter().map(bits).collect::<Vec<_>>()
    };
    assert_eq!(build(true), build(false));
}

/// Every group of a design is remembered, not only the last few.
#[test]
fn many_groups_are_all_remembered() {
    let mut shop = Shop::new(MAT);
    const GROUPS: usize = 12;
    for n in 0..GROUPS {
        let (x, y) = (10.0 + 70.0 * (n % 4) as f64, 10.0 + 90.0 * (n / 4) as f64);
        // Each is another drawing.
        let k = 40.0 + n as f64;
        let c = shop.shape("c", [x, y, k, 30.0], &cee(k, 30.0, 5.0));
        let r = shop.rect("r", [x, y + 32.0, 25.0, 12.0]);
        let own = frame(Rect::new(x, y, x + 60.0, y + 80.0));
        let made = |shop: &mut Shop| group(shop, &[c, r], json!({ "frame": own }));
        assert_eq!(packs(&mut shop, made), 1, "{n}");
    }
    // Every group is arranged again, and none has changed.
    let mut p = shop.s.profiles.plotter("silhouette-cameo-2").unwrap();
    p.id = "mine".into();
    p.name = "mine".into();
    let from = "silhouette-cameo-2";
    shop.s.profiles.save_user_plotter(&p, from).unwrap();
    let (again, _) = took(&mut shop, |shop| shop.s.refresh_arrangements());
    assert_eq!((again.plans, again.packs), (GROUPS, 0));
}

// ------------------------------------------------------------ while it moves

/// One step of a run of moves, as the arrow keys send it.
pub(crate) fn nudge(shop: &mut Shop, id: u64, dy: f64, origin: Origin) {
    let step = json!({ "ids": [id], "dx_mm": 0.0, "dy_mm": dy, "coalesce_key": "nudge-1" });
    shop.s.execute("object.move", step, origin).unwrap();
}

/// While something moves beside a group, the group waits. It is packed once
/// when that ends, and all of it is one step to undo.
#[test]
fn a_run_of_moves_packs_a_group_once() {
    let steps = |shop: &Shop| shop.s.doc().undo.undo_len();
    let (mut shop, g, wall) = with_wall();
    let (was, before) = (design(&shop), steps(&shop));
    let run = |shop: &mut Shop| (0..10).for_each(|_| nudge(shop, wall, 6.0, Origin::User));
    assert_eq!(packs(&mut shop, run), 0);
    let end = |shop: &mut Shop| assert!(shop.s.settle_moves());
    assert_eq!(packs(&mut shop, end), 1);
    assert!(!shop.s.settle_moves());
    assert_eq!(steps(&shop), before + 1);
    keeps(&shop, 2.0);
    let there = places(&shop);
    undo(&mut shop);
    assert!(design(&shop) == was);
    // In one go it comes to the same places.
    let at_once = json!({ "ids": [wall], "dx_mm": 0.0, "dy_mm": 60.0 });
    shop.run("object.move", at_once);
    assert_eq!(places(&shop), there);
    stays(&mut shop, &g);
}

/// Whatever comes next sees the group at its places, whoever asks.
#[test]
fn the_next_command_ends_a_run_of_moves() {
    for (id, params) in [
        ("document.state", json!({})),
        ("document.check", json!({})),
        ("job.preview", json!({})),
        ("edit.undo", json!({})),
    ] {
        for origin in [Origin::User, Origin::Agent] {
            let (mut shop, _, wall) = with_wall();
            let was = design(&shop);
            nudge(&mut shop, wall, 5.0, Origin::User);
            nudge(&mut shop, wall, 5.0, Origin::User);
            let next = |shop: &mut Shop| shop.s.execute(id, params.clone(), origin).unwrap();
            assert_eq!(packs(&mut shop, next), 1, "{id}");
            assert!(!shop.s.settle_moves(), "{id}");
            if id == "edit.undo" {
                assert!(design(&shop) == was);
            }
        }
    }
    // Back where it began there is nothing to settle and nothing to undo.
    let (mut shop, _, wall) = with_wall();
    let (was, before) = (design(&shop), shop.s.doc().undo.undo_len());
    nudge(&mut shop, wall, 5.0, Origin::User);
    nudge(&mut shop, wall, -5.0, Origin::User);
    assert!(!shop.s.settle_moves());
    assert!(design(&shop) == was);
    assert_eq!(shop.s.doc().undo.undo_len(), before);
}

/// An agent reads the answer of every move, so its group never waits.
#[test]
fn a_move_of_an_agent_arranges_at_once() {
    let (mut shop, _, wall) = with_wall();
    let step = |shop: &mut Shop| nudge(shop, wall, 1.0, Origin::Agent);
    assert_eq!(packs(&mut shop, step), 1);
    assert!(!shop.s.settle_moves());
}

// ------------------------------------------------------------- the material

/// A material that is no longer cut from the back changes no design, but what
/// lies in the way is cut the other way round.
#[test]
fn a_changed_material_reaches_the_group_at_once() {
    const MINE: &str = "own-my-htv-0003";
    let mine = |shop: &mut Shop, back: bool| {
        let edit = |text: String| {
            let was = "cut_from_back = true";
            assert!(text.contains(was));
            text.replace(was, &format!("cut_from_back = {back}"))
        };
        own_type(
            shop.d.config.path(),
            "heat-transfer-vinyl",
            MINE,
            "My iron-on",
            edit,
        );
        shop.s.reload_materials();
        shop.s.refresh_arrangements()
    };
    let mut shop = Shop::new(MAT);
    mine(&mut shop, true);
    run(&mut shop.s, "job.set_material", json!({ "id": MINE }));
    shop.shape("c", [10.0, 10.0, 280.0, 280.0], &cee(280.0, 280.0, 40.0));
    let r = shop.rect("r", [5.0, 5.0, 100.0, 60.0]);
    shop.run("job.set_mirror", json!({ "mirror": "each_group" }));
    let g = group(&mut shop, &[r], json!({ "frame": frame(FRAME) }));
    assert_eq!(g["overflow"], json!([r]), "{g}");
    assert!(mine(&mut shop, false));
    assert_eq!(settings(&shop, &g).overflow, []);
    assert!(mine(&mut shop, true));
    assert_eq!(settings(&shop, &g).overflow, [ObjectId(r)]);
    // The same again is no change.
    assert!(!mine(&mut shop, true));
}

/// The weeding lines are part of what may come too near to an earlier cut.
#[test]
fn weeding_counts_only_beside_earlier_cuts() {
    let weed = json!({ "box": true, "per_object": true, "margin_mm": 4.0, "lines": "off" });
    let (mut shop, _, _) = with_wall();
    let on = |shop: &mut Shop| shop.weed(weed.clone());
    assert_eq!(took(&mut shop, on).0, Took::default());
    let mut shop = cut_cee(5.0);
    let r = shop.rect("r", [10.0, 10.0, 80.0, 50.0]);
    crate::earlier_place::read(&mut shop.s);
    group(&mut shop, &[r], json!({ "frame": frame(FRAME) }));
    let on = |shop: &mut Shop| shop.weed(weed.clone());
    assert!(took(&mut shop, on).0.plans > 0);
}

/// A piece for the group, beside the cuts of an earlier job, and the change of a
/// step that cuts it from another sheet.
fn beside_cuts(what: &str) -> (Shop, u64, Value) {
    let mut shop = cut_cee(5.0);
    let r = shop.rect("r", [10.0, 10.0, 80.0, 50.0]);
    let red = json!({ "id": 1, "material_colour": "#ff0000" });
    let change = match what {
        "colour" => red,
        "material" => json!({ "id": 1, "material_id": "copy-paper" }),
        "tool" => {
            // A pen draws on whatever sheet lies there, its colour is the ink.
            shop.run("steps.set", red);
            json!({ "id": 1, "tool": "pen" })
        }
        _ => {
            // The group is cut in the second step, which has the colour of the
            // first one while the mat stays loaded after that.
            shop.rect("first", [250.0, 150.0, 5.0, 5.0]);
            shop.run("steps.add", json!({ "ids": [r] }));
            shop.run("steps.set", red);
            json!({ "id": 1, "mat_stays_loaded": false })
        }
    };
    (shop, r, change)
}

/// The colour of the sheet, the tool and what lies on the mat already say which
/// sheet a step is cut from, and so which earlier cuts are in the way.
#[test]
fn another_sheet_plans_the_group_again() {
    use crate::earlier_place::read;
    let corner = |b: Rect| b.origin().distance((10.0, 10.0).into());
    for what in ["colour", "tool", "loaded", "material"] {
        let (mut shop, r, change) = beside_cuts(what);
        // The window has read both sheets.
        shop.run("steps.set", change.clone());
        read(&mut shop.s);
        undo(&mut shop);
        read(&mut shop.s);
        let g = group(&mut shop, &[r], json!({ "frame": frame(FRAME) }));
        let was = design(&shop);
        assert!(corner(at(&shop.s, r)) > 10.0, "{what}");
        let (took, _) = took(&mut shop, |shop| shop.run("steps.set", change));
        assert!(took.plans > 0, "{what}: {took:?}");
        // Nothing was cut from another material yet, so its corner is free. A
        // cut that names no colour may be on a sheet of any.
        let there = corner(at(&shop.s, r));
        assert_eq!(there < 0.01, what == "material", "{what}: {there}");
        stays(&mut shop, &g);
        undo(&mut shop);
        assert!(design(&shop) == was, "{what}");
    }
}

/// What was cut from the other sheet is not read yet: the group does not go
/// blindly onto it. The next change finds its place.
#[test]
fn a_group_waits_until_the_cuts_of_the_other_sheet_are_read() {
    let (mut shop, r, change) = beside_cuts("colour");
    crate::earlier_place::read(&mut shop.s);
    let g = group(&mut shop, &[r], json!({ "frame": frame(FRAME) }));
    let was = at(&shop.s, r);
    let (blind, _) = took(&mut shop, |shop| shop.run("steps.set", change));
    assert_eq!(blind, Took::default());
    assert_eq!(at(&shop.s, r), was);
    let slow = |n: u32| json!({ "id": 1, "speed": n });
    crate::earlier_place::read(&mut shop.s);
    let (next, _) = took(&mut shop, |shop| shop.run("steps.set", slow(3)));
    assert!(next.plans > 0, "{next:?}");
    assert_eq!(at(&shop.s, r), was);
    stays(&mut shop, &g);
    let (after, _) = took(&mut shop, |shop| shop.run("steps.set", slow(4)));
    assert_eq!(after, Took::default());
}
