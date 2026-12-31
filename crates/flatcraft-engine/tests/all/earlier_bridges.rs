//! Earlier cuts and what is cut beside the boxes of the objects: bridges,
//! weeding and the alignment cut. At the end the same with many designs.

use std::sync::Mutex;

use flatcraft_engine::earlier::{self, Reading};
use flatcraft_engine::jobs::{FrozenJob, freeze};
use flatcraft_engine::session::{Origin, Session, UnlockedHook};
use flatcraft_engine::{outlines, unlocked};
use flatcraft_path::plan::ToolpathKind;
use kurbo::Rect;
use serde_json::{Value, json};

use crate::calibrate::host_plotter;
use crate::common::{dirs, session};
use crate::cut_list_sheet::Shop;
use crate::earlier::{MAT, cut, frozen, key, next_sheet, now, on, tick, values};
use crate::earlier_place::{
    SLACK, agent, arrange, at, beside, bounds, clear_as_cut, fresh, near_ids, nearest, off_lock,
    on_the_sheet, place, read, taken,
};

/// The lines of every step nearer than `distance` to the cuts on its sheet.
fn too_near(taken: &[Rect], job: &FrozenJob, distance: f64) -> Vec<(ToolpathKind, Rect)> {
    let results = job.steps.iter().filter_map(|s| s.result.as_ref());
    let lines = results.flat_map(|r| &r.plan.toolpaths);
    // Segment by segment: a frame around an earlier cut is not on it.
    let parts = lines.flat_map(|t| {
        t.points
            .windows(2)
            .map(|w| (t.kind, Rect::from_points(w[0], w[1])))
    });
    parts
        .filter(|(_, b)| nearest(taken, *b) < distance - SLACK)
        .collect()
}

/// Whether `document.check` says anything of the earlier cuts.
fn warns(shop: &mut Shop) -> bool {
    let reply = agent(shop, "document.check", json!({}));
    let issues = reply["issues"].as_array().unwrap();
    issues.iter().any(|i| i["code"] == "on_earlier_cut")
}

fn bridge(shop: &mut Shop, from: [f64; 2], to: [f64; 2]) -> u64 {
    let made = shop.run("object.add_bridge", json!({ "points_mm": [from, to] }));
    made["id"].as_u64().unwrap_or_else(|| panic!("{made}"))
}

/// Two pieces with a bridge from one to the other over an earlier cut.
fn over_a_ghost(how: &str) -> (Shop, [u64; 3]) {
    let mut shop = beside(&[[100.0, 40.0, 10.0, 60.0]]);
    let a = shop.rect("a", [40.0, 50.0, 40.0, 40.0]);
    let b = shop.rect("b", [130.0, 50.0, 40.0, 40.0]);
    let over = bridge(&mut shop, [70.0, 70.0], [140.0, 70.0]);
    shop.run("job.set_mirror", json!({ "mirror": how }));
    (shop, [a, b, over])
}

// -------------------------------------------------------------------- bridges

#[test]
fn a_bridge_over_a_ghost_is_seen() {
    for how in ["off", "layout", "each_group"] {
        let (mut shop, [_, _, over]) = over_a_ghost(how);
        let through = too_near(&taken(&shop.s), &frozen(&shop.s), 5.0);
        // Each group in place takes the bridge to the side of its first piece.
        assert!(how == "each_group" || !through.is_empty(), "{how}");
        assert_eq!(warns(&mut shop), !through.is_empty(), "{how}");
        if through.is_empty() {
            continue;
        }
        let reply = agent(&mut shop, "document.check", json!({}));
        let issue = reply["issues"].as_array().unwrap().iter();
        let ids = issue.filter(|i| i["code"] == "on_earlier_cut");
        let ids: Vec<Value> = ids.map(|i| i["object_ids"].clone()).collect();
        assert_eq!(ids, [json!([over])], "{how}");
        assert!(
            matches!(place(&mut shop), earlier::Placed::Moved(_)),
            "{how}"
        );
        clear_as_cut(&shop.s, 5.0);
        assert!(!warns(&mut shop), "{how}");
    }
}

#[test]
fn arranged_pieces_with_a_bridge_are_clear_or_named() {
    for how in ["off", "layout", "each_group"] {
        let (mut shop, _) = over_a_ghost(how);
        let reply = arrange(&mut shop);
        let near = too_near(&taken(&shop.s), &frozen(&shop.s), 5.0);
        assert!(
            near.is_empty() || !near_ids(&reply).is_empty(),
            "{how}: {near:?}"
        );
        // Without moving anything it is said too.
        let (mut shop, [a, b, over]) = over_a_ghost("off");
        let still = json!({ "ids": [a, b, over], "dx_mm": 0.5 });
        assert_eq!(near_ids(&agent(&mut shop, "object.move", still)), [over]);
    }
}

/// The band fills the notch of a "U" and stands out of its box by half.
#[test]
fn a_bridge_over_the_notch_of_one_object() {
    for how in ["off", "layout"] {
        // At the edge of the mat the band would stand out of it.
        let mut shop = beside(&[[6.0, 6.0, 285.0, 100.0]]);
        let u = "M0 0H15V30H45V0H60V50H0Z";
        let id = shop.shape("u", [40.0, 112.0, 60.0, 50.0], u);
        shop.run("job.set_mirror", json!({ "mirror": how }));
        let over = bridge(&mut shop, [50.0, 112.0], [90.0, 112.0]);
        let wide = json!({ "ids": [over], "width_mm": 8.0 });
        shop.run("object.set_bridge", wide);
        // The object alone is clear.
        assert!(nearest(&taken(&shop.s), at(&shop.s, id)) >= 5.0);
        assert!(!too_near(&taken(&shop.s), &frozen(&shop.s), 5.0).is_empty());
        assert!(warns(&mut shop));
        let there = json!({ "ids": [id], "x_mm": 40.0, "y_mm": 112.0 });
        for tool in [
            "arrange.next_to_earlier_cuts",
            "arrange.auto",
            "object.place_beside",
        ] {
            shop.run("object.move", there.clone());
            let params = match tool {
                "arrange.next_to_earlier_cuts" => json!({}),
                _ => json!({ "ids": [id] }),
            };
            let reply = agent(&mut shop, tool, params);
            clear_as_cut(&shop.s, 5.0);
            assert_eq!(near_ids(&reply), [] as [u64; 0], "{how} {tool}");
        }
    }
}

// -------------------------------------------------------------------- weeding

/// The box goes around the whole group, and lines without a box across all of
/// the design, whatever "per object" says.
#[test]
fn weeding_of_groups_and_lines_alone() {
    for (weed, group) in [
        (
            json!({ "box": true, "per_object": true, "margin_mm": 3.0, "lines": "horizontal", "spacing_mm": 5.0 }),
            true,
        ),
        (
            json!({ "box": false, "per_object": true, "margin_mm": 3.0, "lines": "horizontal", "spacing_mm": 5.0 }),
            false,
        ),
    ] {
        let mut shop = beside(&[[100.0, 60.0, 10.0, 10.0]]);
        let a = shop.rect("a", [40.0, 40.0, 30.0, 50.0]);
        let b = shop.rect("b", [140.0, 40.0, 30.0, 50.0]);
        if group {
            shop.run("object.group", json!({ "ids": [a, b] }));
        }
        shop.weed(weed);
        assert!(!too_near(&taken(&shop.s), &frozen(&shop.s), 5.0).is_empty());
        assert!(warns(&mut shop), "{group}");
        assert!(matches!(place(&mut shop), earlier::Placed::Moved(_)));
        clear_as_cut(&shop.s, 5.0);
    }
}

/// At the edge of the cutting area the box has less room than its margin.
#[test]
fn a_weed_box_at_the_edge() {
    let mut shop = beside(&[[8.0, 100.0, 10.0, 10.0]]);
    shop.rect("above", [8.0, 40.0, 30.0, 20.0]);
    shop.rect("below", [8.0, 150.0, 30.0, 20.0]);
    shop.weed(json!({ "box": true, "margin_mm": 10.0, "lines": "off" }));
    let near = too_near(&taken(&shop.s), &frozen(&shop.s), 5.0);
    assert!(!near.is_empty());
    assert!(warns(&mut shop));
}

/// The margin is room a packed piece takes next to an earlier cut.
#[test]
fn the_weeding_of_a_packed_piece_keeps_clear() {
    for (bridged, weed) in [(false, true), (true, false), (true, true)] {
        let mut shop = beside(&[[6.0, 6.0, 100.0, 150.0]]);
        if bridged {
            shop.shape("u", [120.0, 120.0, 60.0, 50.0], "M0 0H15V30H45V0H60V50H0Z");
            let over = bridge(&mut shop, [130.0, 120.0], [170.0, 120.0]);
            shop.run(
                "object.set_bridge",
                json!({ "ids": [over], "width_mm": 8.0 }),
            );
        } else {
            shop.rect("r", [120.0, 120.0, 40.0, 30.0]);
        }
        if weed {
            shop.weed(json!({ "box": true, "per_object": true, "margin_mm": 6.0, "lines": "off" }));
        }
        let picks = [shop.pick("Rocket", 4)];
        let sheet = shop.join(&picks, on_the_sheet(&shop, &picks));
        assert!(sheet.placed[0].1 >= 2);
        shop.s.doc_mut().document = sheet.document;
        clear_as_cut(&shop.s, 5.0);
    }
}

// ------------------------------------------------------- what follows an object

/// An outline in another step is cut on another sheet, and goes with its
/// source: so the source keeps clear there too.
#[test]
fn what_follows_an_object_keeps_clear_on_its_own_sheet() {
    for follower in ["object.offset", "object.project"] {
        let mut shop = Shop::new(MAT);
        let ends = crate::stored_jobs::Ends::default();
        shop.s.use_transports(Box::new(ends));
        values(&mut shop, 1);
        shop.rect("one", [250.0, 250.0, 20.0, 20.0]);
        next_sheet(&mut shop, "copy-paper", 6.0);
        let big = shop.s.doc().document.objects.last().unwrap().id.0;
        let size =
            json!({ "ids": [big], "width_mm": 120.0, "height_mm": 200.0, "keep_aspect": false });
        shop.run("object.scale", size);
        shop.run(
            "object.move",
            json!({ "ids": [big], "x_mm": 6.0, "y_mm": 6.0 }),
        );
        on(&mut shop.s);
        crate::earlier::active(&mut shop, 2);
        cut(&mut shop.s);

        fresh(&mut shop);
        let a = shop.rect("a", [200.0, 100.0, 20.0, 20.0]);
        next_sheet(&mut shop, "copy-paper", 150.0);
        let own = shop.s.doc().document.objects.last().unwrap().id.0;
        shop.run("object.delete", json!({ "ids": [own] }));
        let made = match follower {
            "object.offset" => {
                let made = shop.run(follower, json!({ "ids": [a], "distance_mm": 2.0 }));
                let id = made["created"][0].as_u64().unwrap();
                shop.run("object.set_step", json!({ "ids": [id], "step": 2 }));
                id
            }
            _ => shop.run(follower, json!({ "ids": [a], "step": 2 }))["projections"][0]
                .as_u64()
                .unwrap(),
        };
        crate::earlier::active(&mut shop, 1);
        let reply = agent(&mut shop, "arrange.auto", json!({ "ids": [a] }));
        assert_eq!(near_ids(&reply), [] as [u64; 0], "{follower}: {reply}");
        crate::earlier::active(&mut shop, 2);
        let on_paper = taken(&shop.s);
        assert_eq!(on_paper.len(), 1);
        for id in [a, made] {
            let gap = nearest(&on_paper, at(&shop.s, id));
            assert!(gap >= 5.0 - SLACK, "{follower}: {gap}");
        }
    }
}

/// The frame goes along with no earlier cut in it: its objects would be
/// arranged anew.
#[test]
fn the_frame_of_a_group_is_part_of_the_block() {
    // The first pushes the design to the right. There the second is clear of
    // its objects, but not of the frame.
    let mut shop = beside(&[[40.0, 30.0, 25.0, 20.0], [148.0, 120.0, 20.0, 20.0]]);
    let id = shop.rect("r", [60.0, 60.0, 20.0, 20.0]);
    let frame = json!({ "x": 60.0, "y": 60.0, "w": 80.0, "h": 80.0 });
    let made = json!({ "ids": [id], "frame": frame });
    let group = agent(&mut shop, "group.auto_arrange", made)["group_id"].clone();
    assert!(group.is_u64());
    shop.rect("on it", [60.0, 30.0, 20.0, 20.0]);
    assert!(matches!(place(&mut shop), earlier::Placed::Moved(_)));
    let doc = &shop.s.doc().document;
    let frame = doc.groups[0].auto_arrange.as_ref().unwrap().frame;
    let gap = nearest(&taken(&shop.s), frame);
    assert!(gap >= 5.0 - SLACK, "{gap}: {frame:?}");
    clear_as_cut(&shop.s, 5.0);
}

// ------------------------------------------------------------- what is answered

#[test]
fn copies_and_moves_say_what_they_lie_on() {
    let mut shop = beside(&[[100.0, 40.0, 30.0, 30.0]]);
    let id = shop.rect("r", [60.0, 40.0, 20.0, 20.0]);
    let made = agent(&mut shop, "object.copies", json!({ "id": id, "count": 2 }));
    assert!(!near_ids(&made).is_empty(), "{made}");
    undo(&mut shop);
    let around = json!({ "ids": [id], "count": 4, "center_mm": [92.0, 50.0] });
    let made = agent(&mut shop, "object.circular_copies", around);
    assert!(!near_ids(&made).is_empty(), "{made}");
    undo(&mut shop);
    let made = agent(
        &mut shop,
        "object.move",
        json!({ "ids": [id], "dx_mm": 30.0 }),
    );
    assert_eq!(near_ids(&made), [id]);
}

/// `id` with `params` puts something new on a mat that is taken but for its
/// edge, and says so.
#[track_caller]
fn new_one_is_said(id: &str, params: Value) {
    let mut shop = beside(&[[8.0, 8.0, 280.0, 280.0]]);
    shop.s
        .set_fonts(flatcraft_import::text::testing::fixed_library());
    let made = agent(&mut shop, id, params);
    let new = made["id"].as_u64().unwrap_or_else(|| panic!("{made}"));
    assert_eq!(made["earlier_cuts"]["too_near"], json!([new]), "{made}");
}

/// Beside an earlier cut a square is free as it is, and `id` with `params`
/// brings it too near.
#[track_caller]
fn larger_one_is_said(id: &str, mut params: Value) {
    let mut shop = beside(&[[100.0, 40.0, 30.0, 30.0]]);
    let r = shop.rect("r", [70.0, 45.0, 20.0, 20.0]);
    params["ids"] = json!([r]);
    let made = agent(&mut shop, id, params);
    let near = made["earlier_cuts"]["too_near"].as_array();
    assert!(near.is_some_and(|near| !near.is_empty()), "{made}");
}

#[test]
fn a_new_text_says_what_it_lies_on() {
    let at = json!({ "x": 100.0, "y": 100.0 });
    let params = json!({ "text": "Hi", "size_mm": 20.0, "at": at });
    new_one_is_said("object.text", params);
}

#[test]
fn a_new_basic_shape_says_what_it_lies_on() {
    new_one_is_said("object.add_basic_shape", json!({ "kind": "rectangle" }));
}

#[test]
fn a_larger_object_says_what_it_lies_on() {
    larger_one_is_said("object.scale", json!({ "factor": 3.0 }));
}

#[test]
fn an_outline_around_an_object_says_what_it_lies_on() {
    larger_one_is_said("object.offset", json!({ "distance_mm": 8.0 }));
}

fn undo(shop: &mut Shop) {
    shop.run("edit.undo", json!({}));
}

fn file(shop: &Shop) -> std::path::PathBuf {
    let path = shop.d.config.path().join("fox.svg");
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;
    std::fs::write(&path, svg).unwrap();
    path
}

#[test]
fn an_import_goes_beside_earlier_cuts() {
    let mut shop = beside(&[[6.0, 6.0, 60.0, 60.0]]);
    let params = json!({ "path": file(&shop), "place": "beside" });
    // Nobody read the files: it stays, and says it.
    let ids = |v: &Value| v["id"].as_u64().unwrap();
    let out = shop
        .s
        .execute("object.import", params.clone(), Origin::User)
        .unwrap();
    assert_eq!(out["placed_beside"], false);
    let said = out["warnings"].to_string();
    assert!(said.contains("not read yet"), "{said}");
    assert!(nearest(&taken(&shop.s), at(&shop.s, ids(&out))) < 0.0);
    undo(&mut shop);
    // Read first, as for an agent.
    let config = shop.d.config.path().to_path_buf();
    let other = tempfile::tempdir().unwrap();
    let copy = other.path().join("fox.svg");
    std::fs::copy(config.join("fox.svg"), &copy).unwrap();
    let out = agent(
        &mut shop,
        "object.import",
        json!({ "path": copy, "place": "beside" }),
    );
    assert_eq!(out["placed_beside"], true, "{out}");
    assert_eq!(near_ids(&out), [] as [u64; 0]);
    assert!(nearest(&taken(&shop.s), at(&shop.s, ids(&out))) >= 5.0 - SLACK);
}

// ------------------------------------- a plotter that FlatCraft turns the blade for

/// A new design on a Cameo 2 with host compensation, where a job cut `boxes`.
pub(crate) fn steered(boxes: &[[f64; 4]]) -> Shop {
    let d = dirs();
    host_plotter(d.config.path(), "usb-host", "silhouette-cameo-2", 0.3, 0.3);
    let s = session(&d);
    let mut shop = Shop::on(d, s, "usb-host", MAT);
    let ends = crate::stored_jobs::Ends::default();
    shop.s.use_transports(Box::new(ends));
    values(&mut shop, 1);
    let ids: Vec<u64> = boxes.iter().map(|b| shop.rect("earlier", *b)).collect();
    on(&mut shop.s);
    cut(&mut shop.s);
    shop.run("object.delete", json!({ "ids": ids }));
    shop
}

#[test]
fn an_offset_series_names_what_is_missing() {
    let mut shop = steered(&[[20.0, 6.0, 100.0, 280.0]]);
    let there = now(&shop.s).jobs[0].clone();
    shop.rect("other", [200.0, 100.0, 20.0, 20.0]);
    let gone = cut(&mut shop.s);
    std::fs::remove_file(outlines::path(shop.d.config.path(), &gone).unwrap()).unwrap();
    tick(&mut shop.s, &[&there, &gone]);
    let reply = agent(
        &mut shop,
        "tools.offset_series",
        json!({ "offsets_mm": [0.2, 0.3] }),
    );
    let said = reply["warnings"].to_string();
    assert!(said.contains("I do not know where"), "{reply}");
}

/// The warm-up cut lies beside the first line: not on an earlier cut there.
#[test]
fn the_alignment_cut_keeps_clear() {
    let warm_up = |shop: &Shop| {
        let job = frozen(&shop.s);
        let plan = &job.steps[0].result.as_ref().unwrap().plan;
        let first = plan
            .toolpaths
            .first()
            .filter(|t| t.kind == ToolpathKind::Alignment);
        first.map(bounds)
    };
    // Where it goes on an empty mat.
    let design = [100.0, 100.0, 40.0, 40.0];
    let mut shop = steered(&[[6.0, 280.0, 10.0, 10.0]]);
    shop.rect("r", design);
    let free = warm_up(&shop).expect("there is room");

    for distance in [0.0, 1.0, 5.0] {
        // Something small is cut right there.
        let c = free.center();
        let mut shop = steered(&[[c.x - 0.5, c.y - 0.5, 1.0, 1.0]]);
        let sheet = key(&shop.s);
        earlier::set_distance(&mut shop.s, &sheet, distance).unwrap();
        shop.rect("r", design);
        let taken = taken(&shop.s);
        let now = warm_up(&shop).expect("there is room on another side");
        let gap = nearest(&taken, now);
        assert!(gap >= distance.max(1.0) - SLACK, "{distance}: {gap}");
        // The plan an agent looks at is the same.
        read(&mut shop.s);
        let shown = flatcraft_engine::job::build(&shop.s).unwrap();
        assert_eq!(bounds(&shown.plan.toolpaths[0]), now);
    }
    // Everything around it is taken: none, and it says so as ever.
    let mut shop = steered(&[
        [60.0, 60.0, 120.0, 34.0],
        [60.0, 146.0, 120.0, 34.0],
        [60.0, 60.0, 34.0, 120.0],
        [146.0, 60.0, 34.0, 120.0],
    ]);
    shop.rect("r", design);
    assert_eq!(warm_up(&shop), None);
    let job = frozen(&shop.s);
    let r = job.steps[0].result.as_ref().unwrap();
    assert_eq!(r.plan.alignment, flatcraft_path::Alignment::NoRoom);
}

// ----------------------------------------------------- set anew while it packs

#[test]
fn cut_together_notices_the_switch_and_the_distance() {
    for what in ["switch", "distance"] {
        let mut shop = beside(&[[6.0, 6.0, 60.0, 60.0]]);
        shop.s.has_ui = true;
        shop.rect("a", [120.0, 220.0, 20.0, 20.0]);
        let id = shop.pick("Rocket", 2).entry.id.0;
        let sheet = key(&shop.s);
        if what == "switch" {
            earlier::set(&mut shop.s, &sheet, false).unwrap();
        }
        let other = Mutex::new(crate::earlier::window(&shop));
        let hook = move |id: &str| {
            if id == "cut_list.cut_together" {
                let mut s = other.lock().unwrap();
                match what {
                    "switch" => earlier::set(&mut s, &sheet, true).unwrap(),
                    _ => earlier::set_distance(&mut s, &sheet, 30.0).unwrap(),
                }
            }
        };
        shop.s.unlocked_hook = Some(UnlockedHook(std::sync::Arc::new(hook)));
        let cut = json!({ "entries": [{ "id": id, "count": 2 }] });
        let refused = off_lock(&mut shop, |s| {
            unlocked::execute(s, "cut_list.cut_together", cut, Origin::Agent)
        });
        let why = refused.expect_err(what).to_string();
        let set = "What is set for earlier cuts changed while";
        assert!(why.contains(set), "{what}: {why}");
    }
}

// ---------------------------------------------------------------- many designs

/// Numbers that look like chance and are the same every time.
struct Dice(u64);

impl Dice {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = self.0.wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }

    fn mm(&mut self, from: u64, to: u64) -> f64 {
        from as f64 + self.next((to - from) * 4) as f64 / 4.0
    }

    fn one_in(&mut self, n: u64) -> bool {
        self.next(n) == 0
    }
}

/// A design of a few pieces, with bridges, groups, a mirror, weeding and
/// hidden objects now and then.
fn any_design(shop: &mut Shop, dice: &mut Dice) {
    let mut boxes = Vec::new();
    for _ in 0..2 + dice.next(3) {
        let (w, h) = (dice.mm(8, 45), dice.mm(8, 45));
        let at = [dice.mm(15, 230), dice.mm(15, 230)];
        let path = match dice.next(3) {
            0 => format!("M0 0H{w}V{h}H0Z"),
            // An "L" and a "U".
            1 => format!("M0 0H{}V{}H{w}V{h}H0Z", w / 4.0, h * 0.7),
            _ => format!("M0 0H{}V{}H{}V0H{w}V{h}H0Z", w * 0.3, h * 0.6, w * 0.7),
        };
        boxes.push((
            shop.shape("piece", [at[0], at[1], w, h], &path),
            [at[0], at[1], w, h],
        ));
    }
    if !dice.one_in(3) {
        for pair in boxes.windows(2) {
            let edge = |b: &[f64; 4]| [b[0] + b[2] * 0.15, b[1] + b[3] * 0.9];
            let points = json!({ "points_mm": [edge(&pair[0].1), edge(&pair[1].1)] });
            // Two that lie on each other have nothing to bridge.
            let made = shop.s.execute("object.add_bridge", points, Origin::User);
            if let (Ok(made), true) = (made, dice.one_in(2)) {
                let wide = json!({ "ids": [made["id"]], "width_mm": dice.mm(2, 9) });
                shop.run("object.set_bridge", wide);
            }
        }
    }
    if dice.one_in(3) {
        shop.run("object.group", json!({ "ids": [boxes[0].0, boxes[1].0] }));
    }
    if dice.one_in(4) {
        let last = boxes.last().unwrap().0;
        shop.run(
            "object.set_visible",
            json!({ "ids": [last], "visible": false }),
        );
    }
    let how = ["off", "layout", "each_group"][dice.next(3) as usize];
    shop.run("job.set_mirror", json!({ "mirror": how }));
    if dice.one_in(2) {
        let lines = ["off", "horizontal", "both"][dice.next(3) as usize];
        shop.weed(json!({
            "box": dice.one_in(2),
            "per_object": dice.one_in(2),
            "margin_mm": dice.mm(2, 9),
            "lines": lines,
            "spacing_mm": dice.mm(8, 40),
        }));
    } else {
        shop.weed(json!({ "box": false, "lines": "off" }));
    }
}

/// The lines of the plan against the earlier cuts: one that comes too near
/// without a word must not be.
#[test]
fn nothing_comes_too_near_without_a_word() {
    let mut dice = Dice(20_261_229);
    let (mut planned, mut near_before, mut moved) = (0, 0, 0);
    for round in 0..6 {
        let some = 1 + dice.next(4);
        let earlier: Vec<[f64; 4]> = (0..some)
            .map(|_| {
                [
                    dice.mm(8, 240),
                    dice.mm(8, 240),
                    dice.mm(3, 50),
                    dice.mm(3, 50),
                ]
            })
            .collect();
        let mut shop = beside(&earlier);
        let sheet = key(&shop.s);
        let distance = [0.0, 1.0, 5.0][dice.next(3) as usize];
        earlier::set_distance(&mut shop.s, &sheet, distance).unwrap();
        for n in 0..10 {
            shop.empty(MAT);
            values(&mut shop, 1);
            any_design(&mut shop, &mut dice);
            read(&mut shop.s);
            assert!(Reading::of(&shop.s, false).is_empty());
            for way in ["check", "place", "arrange", "beside"] {
                let what = format!("round {round}, design {n}, {way}, {distance} mm");
                let said = match way {
                    "check" => false,
                    "place" => {
                        moved += u32::from(matches!(place(&mut shop), earlier::Placed::Moved(_)));
                        false
                    }
                    "arrange" => !near_ids(&arrange(&mut shop)).is_empty(),
                    _ => {
                        let id = shop.s.doc().document.objects[0].id.0;
                        let params = json!({ "ids": [id] });
                        let moved = off_lock(&mut shop, |s| {
                            unlocked::execute(s, "object.place_beside", params, Origin::Agent)
                        });
                        moved.is_ok_and(|reply| !near_ids(&reply).is_empty())
                    }
                };
                let Some(job) = try_frozen(&shop.s) else {
                    continue;
                };
                planned += 1;
                let near = too_near(&taken(&shop.s), &job, distance);
                near_before += u32::from(way == "check" && !near.is_empty());
                let warned = warns(&mut shop);
                assert!(near.is_empty() || warned, "{what}: {near:?}");
                assert!(
                    !said || warned,
                    "{what}: the answer says more than the check"
                );
            }
        }
    }
    // Else it shows nothing.
    assert!(
        planned > 150 && near_before > 15 && moved > 15,
        "{planned} {near_before} {moved}"
    );
}

fn try_frozen(s: &Session) -> Option<FrozenJob> {
    let doc = s.doc().id();
    let machine = s.destination(doc).unwrap().machine.unwrap();
    freeze(s, doc, &machine, None, None).ok()
}

/// Packed sheets the same way.
#[test]
fn no_packed_piece_comes_too_near() {
    let mut dice = Dice(7);
    let mut lines = 0;
    for round in 0..8 {
        let earlier: Vec<[f64; 4]> = (0..2)
            .map(|_| {
                [
                    dice.mm(8, 200),
                    dice.mm(8, 200),
                    dice.mm(5, 90),
                    dice.mm(5, 90),
                ]
            })
            .collect();
        let mut shop = beside(&earlier);
        any_design(&mut shop, &mut dice);
        let all = shop.s.doc().document.objects.iter().map(|o| o.id.0);
        let all: Vec<u64> = all.collect();
        // Small enough to go more than once.
        shop.run(
            "object.scale",
            json!({ "ids": all, "factor": 0.35, "group": true }),
        );
        let picks = [shop.pick("Rocket", 5)];
        let Ok(sheet) =
            flatcraft_engine::cut_list::sheet::join(&shop.s, &picks, on_the_sheet(&shop, &picks))
        else {
            continue;
        };
        if sheet.placed.is_empty() {
            continue;
        }
        shop.s.doc_mut().document = sheet.document;
        let job = frozen(&shop.s);
        let near = too_near(&taken(&shop.s), &job, 5.0);
        assert!(near.is_empty(), "round {round}: {near:?}");
        lines += 1;
    }
    assert!(lines > 3, "{lines}");
}
