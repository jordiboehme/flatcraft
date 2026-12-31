//! A new job goes around the earlier cuts on its sheet (`earlier::around`):
//! placed as one block, arranged, in Auto-arrange groups and on the cut list.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use flatcraft_core::document::ObjectId;
use flatcraft_engine::calibrate;
use flatcraft_engine::commands::placed_bounds;
use flatcraft_engine::cut_list::sheet::Options;
use flatcraft_engine::cut_list::store;
use flatcraft_engine::earlier::around::{OnSheet, UNREAD};
use flatcraft_engine::earlier::{self, Look, Placed, Reading};
use flatcraft_engine::jobs::FrozenJob;
use flatcraft_engine::outlines;
use flatcraft_engine::session::{CommandError, Origin, Session, UnlockedHook};
use flatcraft_engine::unlocked;
use flatcraft_path::Toolpath;
use kurbo::{Rect, Vec2};
use serde_json::{Value, json};

use crate::calibrate::host_plotter;
use crate::common::{dirs, import_svg, run, session};
use crate::cut_list_sheet::{PLAIN, Shop};
use crate::earlier::{
    BLUE, MAT, RED, ROLL, active, colour, cut, frozen, key, next_sheet, now, on, pick,
    set_material, tick, values, window,
};

/// How much nearer than asked for a packed box may be, mm.
pub(crate) const SLACK: f64 = 3e-3;

/// A new design on the sheet where an earlier job cut `boxes`.
pub(crate) fn beside(boxes: &[[f64; 4]]) -> Shop {
    beside_job(boxes, |_| ())
}

fn beside_job(boxes: &[[f64; 4]], with: impl FnOnce(&mut Shop)) -> Shop {
    let mut shop = Shop::new(MAT);
    let ends = crate::stored_jobs::Ends::default();
    shop.s.use_transports(Box::new(ends));
    values(&mut shop, 1);
    for b in boxes {
        shop.rect("earlier", *b);
    }
    with(&mut shop);
    on(&mut shop.s);
    cut(&mut shop.s);
    fresh(&mut shop);
    shop
}

/// An empty design in a window of its own.
pub(crate) fn fresh(shop: &mut Shop) {
    shop.s = window(shop);
    values(shop, 1);
}

/// Reads the earlier cuts, as the window does on a worker.
pub(crate) fn read(s: &mut Session) {
    let known = Reading::of(s, false).read();
    earlier::hand_in(s, known);
}

pub(crate) fn off_lock<T>(shop: &mut Shop, f: impl FnOnce(&Mutex<Session>) -> T) -> T {
    let other = window(shop);
    let session = Mutex::new(std::mem::replace(&mut shop.s, other));
    let out = f(&session);
    shop.s = session.into_inner().unwrap();
    out
}

pub(crate) fn place(shop: &mut Shop) -> Placed {
    let done = off_lock(shop, earlier::place).unwrap();
    assert_eq!(done.missing, [] as [String; 0]);
    done.placed
}

pub(crate) fn agent(shop: &mut Shop, id: &str, params: Value) -> Value {
    off_lock(shop, |s| unlocked::execute(s, id, params, Origin::Agent))
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// Arranges all of the design.
pub(crate) fn arrange(shop: &mut Shop) -> Value {
    let all = shop.s.doc().document.objects.iter().map(|o| o.id.0);
    let ids: Vec<u64> = all.collect();
    agent(shop, "arrange.auto", json!({ "ids": ids }))
}

pub(crate) fn at(s: &Session, id: u64) -> Rect {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    placed_bounds(o, flatcraft_engine::commands::knife_of(s)).unwrap()
}

/// All of the design, to compare.
fn design_of(s: &Session) -> String {
    format!("{:?}", s.doc().document)
}

/// The boxes of the ticked jobs on the sheet of the active step.
pub(crate) fn taken(s: &Session) -> Vec<Rect> {
    Look::of(s).unwrap().ghosts().boxes
}

/// The distance between two boxes, across or along: negative when they
/// overlap.
fn apart(a: Rect, b: Rect) -> f64 {
    let x = (b.x0 - a.x1).max(a.x0 - b.x1);
    x.max((b.y0 - a.y1).max(a.y0 - b.y1))
}

pub(crate) fn nearest(boxes: &[Rect], b: Rect) -> f64 {
    let all = boxes.iter().map(|g| apart(*g, b));
    all.reduce(f64::min).unwrap()
}

pub(crate) fn bounds(line: &Toolpath) -> Rect {
    let first = Rect::from_points(line.points[0], line.points[0]);
    line.points.iter().fold(first, |b, p| b.union_pt(*p))
}

/// The boxes of the lines the job of each step cuts, weeding too.
fn lines(job: &FrozenJob, step: usize) -> Vec<Rect> {
    let plan = &job.steps[step].result.as_ref().unwrap().plan;
    plan.toolpaths.iter().map(bounds).collect()
}

#[track_caller]
pub(crate) fn clear_as_cut(s: &Session, distance: f64) {
    let taken = taken(s);
    for line in lines(&frozen(s), 0) {
        let gap = nearest(&taken, line);
        assert!(gap >= distance - SLACK, "{line:?} is {gap} from a cut");
    }
}

fn undo(s: &mut Session) -> Result<Value, CommandError> {
    s.execute("edit.undo", json!({}), Origin::User)
}

pub(crate) fn near_ids(reply: &Value) -> Vec<u64> {
    serde_json::from_value(reply["earlier_cuts"]["too_near"].clone()).unwrap()
}

// --------------------------------------------------------------- as one block

#[test]
fn a_design_on_a_ghost_moves_as_one() {
    let mut shop = beside(&[[30.0, 40.0, 20.0, 10.0]]);
    let on_it = shop.rect("a", [35.0, 42.0, 20.0, 10.0]);
    let beside_it = shop.rect("b", [70.0, 45.0, 10.0, 10.0]);
    let before = [on_it, beside_it].map(|id| at(&shop.s, id));
    let design = design_of(&shop.s);
    let Placed::Moved(d) = place(&mut shop) else {
        panic!("it stayed");
    };
    assert!(d != Vec2::ZERO);
    for (id, b) in [on_it, beside_it].into_iter().zip(before) {
        let now = at(&shop.s, id);
        assert!((now.origin() - (b.origin() + d)).hypot() < 1e-9);
        assert!((now.size() - b.size()).to_vec2().hypot() < 1e-9);
    }
    clear_as_cut(&shop.s, 5.0);
    // One step, and it is there already.
    let moved = design_of(&shop.s);
    assert_eq!(place(&mut shop), Placed::Free);
    assert_eq!(design_of(&shop.s), moved);
    undo(&mut shop.s).unwrap();
    assert_eq!(design_of(&shop.s), design);
}

#[test]
fn a_free_design_stays() {
    let mut shop = beside(&[[30.0, 40.0, 20.0, 10.0]]);
    let edge = taken(&shop.s)[0].x1;
    // Exactly the distance is enough.
    let r = shop.rect("a", [0.0, 40.0, 20.0, 10.0]);
    let to = edge + 5.0;
    shop.run(
        "object.move",
        json!({ "ids": [r], "x_mm": to, "y_mm": 40.0 }),
    );
    let revision = shop.s.doc().revision();
    assert_eq!(place(&mut shop), Placed::Free);
    assert_eq!(shop.s.doc().revision(), revision);
    let nearer = json!({ "ids": [r], "x_mm": to - 0.1, "y_mm": 40.0 });
    shop.run("object.move", nearer);
    assert!(matches!(place(&mut shop), Placed::Moved(_)));
}

#[test]
fn no_room_moves_nothing() {
    let mut shop = beside(&[[20.0, 20.0, 260.0, 260.0]]);
    shop.rect("a", [100.0, 100.0, 40.0, 40.0]);
    let before = design_of(&shop.s);
    assert_eq!(place(&mut shop), Placed::NoRoom);
    assert_eq!(design_of(&shop.s), before);
    let reply = agent(&mut shop, "arrange.next_to_earlier_cuts", json!({}));
    assert_eq!(reply["placed"], "no_room");
    assert!(reply["why"].as_str().unwrap().contains("no free spot"));
    assert_eq!(near_ids(&reply).len(), 1);
}

/// The frame around the design and the lines in it are cut as well.
#[test]
fn weeding_lines_go_with_the_design() {
    let mut shop = beside(&[[60.0, 40.0, 10.0, 10.0]]);
    // The earlier cut lies between the two.
    shop.rect("a", [20.0, 40.0, 10.0, 10.0]);
    shop.rect("b", [100.0, 40.0, 10.0, 10.0]);
    assert_eq!(place(&mut shop), Placed::Free);
    shop.weed(json!({ "box": true, "margin_mm": 4.0, "lines": "horizontal", "spacing_mm": 5.0 }));
    let told = agent(&mut shop, "document.check", json!({}));
    let said = told["issues"].as_array().unwrap().iter();
    let said = said.filter(|i| i["code"] == "on_earlier_cut");
    let said: Vec<&str> = said.map(|i| i["message"].as_str().unwrap()).collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("weeding lines"), "{said:?}");
    assert!(matches!(place(&mut shop), Placed::Moved(_)));
    clear_as_cut(&shop.s, 5.0);
}

// ------------------------------------------------------------------- arranging

#[test]
fn auto_arrange_keeps_the_distance() {
    // Nearer than, as far as and further than the pieces lie apart.
    for (distance, spacing) in [(5.0, 5.0), (12.0, 5.0), (1.0, 5.0), (5.0, 0.0)] {
        // The top left corner is taken.
        let mut shop = beside(&[[6.0, 6.0, 60.0, 280.0]]);
        let sheet = key(&shop.s);
        earlier::set_distance(&mut shop.s, &sheet, distance).unwrap();
        let ids: Vec<u64> = (0..4)
            .map(|i| shop.rect("r", [20.0 * f64::from(i), 50.0, 15.0, 15.0]))
            .collect();
        read(&mut shop.s);
        let reply = shop.run("arrange.auto", json!({ "ids": ids, "spacing_mm": spacing }));
        assert_eq!(reply["placed"].as_array().unwrap().len(), 4);
        assert_eq!(near_ids(&reply), [] as [u64; 0]);
        let taken = taken(&shop.s);
        let boxes: Vec<Rect> = ids.iter().map(|id| at(&shop.s, *id)).collect();
        let gaps: Vec<f64> = boxes.iter().map(|b| nearest(&taken, *b)).collect();
        let least = gaps.iter().copied().fold(f64::MAX, f64::min);
        assert!((least - distance).abs() < SLACK, "{distance}: {gaps:?}");
        // The new pieces keep their own distance.
        for (i, b) in boxes.iter().enumerate() {
            let others = [&boxes[..i], &boxes[i + 1..]].concat();
            assert!((nearest(&others, *b) - spacing).abs() < SLACK, "{boxes:?}");
        }
    }
}

const LINE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="260mm" height="1mm" viewBox="0 0 260 1"><path d="M0 0H260" fill="none" stroke="black"/></svg>"#;

/// A straight line is a box without a height.
#[test]
fn a_line_takes_its_room() {
    let mut shop = beside_job(&[], |shop| {
        let id = import_svg(&mut shop.s, "line", LINE);
        shop.run(
            "object.move",
            json!({ "ids": [id], "x_mm": 20.0, "y_mm": 60.0 }),
        );
    });
    let line = taken(&shop.s);
    assert_eq!(line.len(), 1);
    assert!(
        line[0].height() < 1e-9 && line[0].width() > 250.0,
        "{line:?}"
    );
    let r = shop.rect("r", [100.0, 55.0, 20.0, 10.0]);
    let told = agent(&mut shop, "document.check", json!({}));
    assert!(told.to_string().contains("on_earlier_cut"), "{told}");
    agent(&mut shop, "object.place_beside", json!({ "ids": [r] }));
    assert!(nearest(&line, at(&shop.s, r)) >= 5.0 - SLACK);
    // Too tall for the room above it.
    let tall = shop.rect("tall", [100.0, 20.0, 20.0, 52.0]);
    arrange(&mut shop);
    for id in [r, tall] {
        assert!(nearest(&line, at(&shop.s, id)) >= 5.0 - SLACK);
    }
    shop.run(
        "object.move",
        json!({ "ids": [r], "x_mm": 100.0, "y_mm": 55.0 }),
    );
    assert!(matches!(place(&mut shop), Placed::Moved(_)));
    assert!(nearest(&line, at(&shop.s, r)) >= 5.0 - SLACK);
}

#[test]
fn place_beside_keeps_clear() {
    let mut shop = beside(&[[60.0, 40.0, 40.0, 40.0]]);
    let old = shop.rect("old", [10.0, 40.0, 30.0, 40.0]);
    let new = shop.rect("new", [20.0, 45.0, 20.0, 20.0]);
    let was = at(&shop.s, old);
    let reply = agent(&mut shop, "object.place_beside", json!({ "ids": [new] }));
    assert_eq!(near_ids(&reply), [] as [u64; 0]);
    assert_eq!(reply["earlier_cuts"]["distance_mm"], 5.0);
    assert_eq!(at(&shop.s, old), was);
    assert!(nearest(&taken(&shop.s), at(&shop.s, new)) >= 5.0 - SLACK);
    assert!(apart(was, at(&shop.s, new)) >= 5.0 - SLACK);
    // Files that are laid out in rows go around them too.
    let more: Vec<u64> = (0..3)
        .map(|_| shop.rect("more", [60.0, 40.0, 25.0, 25.0]))
        .collect();
    agent(&mut shop, "arrange.side_by_side", json!({ "ids": more }));
    for id in more {
        assert!(nearest(&taken(&shop.s), at(&shop.s, id)) >= 5.0 - SLACK);
    }
}

#[test]
fn auto_groups_keep_clear() {
    for around_others in [true, false] {
        let mut shop = beside(&[[20.0, 20.0, 30.0, 30.0]]);
        let ids: Vec<u64> = (0..4)
            .map(|i| shop.rect("r", [150.0 + 20.0 * f64::from(i), 200.0, 15.0, 15.0]))
            .collect();
        let frame = json!({ "x": 10.0, "y": 10.0, "w": 100.0, "h": 100.0 });
        let made = agent(
            &mut shop,
            "group.auto_arrange",
            json!({ "ids": ids, "frame": frame, "around_others": around_others }),
        );
        assert_eq!(near_ids(&made), [] as [u64; 0], "{made}");
        let clear = |shop: &Shop| {
            let taken = taken(&shop.s);
            (ids.iter()).all(|id| nearest(&taken, at(&shop.s, *id)) >= 5.0 - SLACK)
        };
        assert!(clear(&shop), "{around_others}");
        // Every later change arranges it again.
        let scale = json!({ "ids": [ids[0]], "width_mm": 25.0, "height_mm": 25.0 });
        agent(&mut shop, "object.scale", scale);
        assert!(clear(&shop), "{around_others} after a change");
        // Copies too.
        let source = shop.rect("source", [150.0, 250.0, 10.0, 10.0]);
        shop.run("object.delete", json!({ "ids": ids }));
        let copies = json!({
            "id": source,
            "frame": frame,
            "around_others": around_others
        });
        let made = agent(&mut shop, "group.auto_copy", copies);
        assert!(made["count"].as_u64().unwrap() > 4, "{made}");
        assert_eq!(near_ids(&made), [] as [u64; 0]);
    }
}

// ---------------------------------------------------------------- the cut list

pub(crate) fn on_the_sheet(
    shop: &Shop,
    picks: &[flatcraft_engine::cut_list::sheet::Pick],
) -> Options {
    Options {
        earlier: OnSheet::read(&shop.s, picks),
        ..PLAIN
    }
}

#[test]
fn the_cut_list_packs_around_ghosts() {
    let mut shop = beside(&[[6.0, 6.0, 100.0, 100.0], [200.0, 6.0, 50.0, 250.0]]);
    shop.rect("a", [120.0, 120.0, 40.0, 30.0]);
    let picks = [shop.pick("Rocket", 6)];
    let options = on_the_sheet(&shop, &picks);
    assert_eq!(options.earlier.boxes, taken(&shop.s));
    let sheet = shop.join(&picks, options);
    assert_eq!(sheet.placed[0].1, 6);
    let taken = taken(&shop.s);
    let boxes: Vec<Rect> = (sheet.document.objects.iter())
        .map(|o| placed_bounds(o, flatcraft_engine::commands::knife_of(&shop.s)).unwrap())
        .collect();
    assert!(boxes.iter().all(|b| nearest(&taken, *b) >= 5.0 - SLACK));
    assert!(
        (boxes.iter()).any(|b| (nearest(&taken, *b) - 5.0).abs() < SLACK),
        "right next to them: {boxes:?}"
    );
}

#[test]
fn what_does_not_fit_stays_ticked() {
    let mut shop = beside(&[[6.0, 6.0, 285.0, 180.0]]);
    shop.rect("a", [120.0, 220.0, 80.0, 70.0]);
    let picks = [shop.pick("Rocket", 9)];
    let id = picks[0].entry.id.clone();
    let ticked = now(&shop.s).jobs;
    let sheet = shop.join(&picks, on_the_sheet(&shop, &picks));
    assert_eq!((sheet.placed[0].1, sheet.left[0].1), (3, 6));
    let layout = sheet.clone().for_layout();
    assert_eq!(layout.objects.len(), 3);
    assert_eq!(now(&shop.s).jobs, ticked);
    // It is on the cut list all the same.
    store::design(shop.d.config.path(), &id).unwrap();
}

/// A job that has no outline any more may lie anywhere.
#[test]
fn a_missing_outline_is_said() {
    let mut shop = beside(&[[30.0, 40.0, 20.0, 10.0]]);
    let there = now(&shop.s).jobs[0].clone();
    shop.rect("other", [120.0, 40.0, 20.0, 10.0]);
    let gone = cut(&mut shop.s);
    std::fs::remove_file(outlines::path(shop.d.config.path(), &gone).unwrap()).unwrap();
    fresh(&mut shop);
    tick(&mut shop.s, &[&there, &gone]);
    let r = shop.rect("r", [35.0, 42.0, 20.0, 10.0]);
    let reply = arrange(&mut shop);
    let said = |reply: &Value| {
        let missing = reply["earlier_cuts"]["missing"].as_array().unwrap().clone();
        let warnings = reply["earlier_cuts"]["warnings"].to_string();
        assert_eq!(missing.len(), 1);
        assert!(missing[0].as_str().unwrap().contains("no outline"));
        assert!(warnings.contains("I do not know where"), "{warnings}");
    };
    said(&reply);
    // Still around the other one.
    assert!(nearest(&taken(&shop.s), at(&shop.s, r)) >= 5.0 - SLACK);
    said(&agent(
        &mut shop,
        "object.place_beside",
        json!({ "ids": [r] }),
    ));
    said(&agent(&mut shop, "arrange.next_to_earlier_cuts", json!({})));
    let done = off_lock(&mut shop, earlier::place).unwrap();
    assert_eq!((done.placed, done.missing.len()), (Placed::Free, 1));
    let check = agent(&mut shop, "document.check", json!({})).to_string();
    assert!(check.contains("I do not know where"), "{check}");
    let picks = [shop.pick("Rocket", 1)];
    let sheet = shop.join(&picks, on_the_sheet(&shop, &picks));
    let said = sheet.warnings.concat();
    assert!(said.contains("I do not know where"), "{said}");
}

// ------------------------------------------------------------------- as it cuts

/// What the plan of a mirrored job cuts keeps clear, whichever way it was
/// placed.
#[test]
fn a_mirrored_design_keeps_clear_as_cut() {
    for how in ["layout", "each_group"] {
        for way in ["place", "arrange", "beside", "cut list"] {
            let mut shop = beside(&[[90.0, 6.0, 30.0, 200.0], [6.0, 100.0, 40.0, 40.0]]);
            let wide = shop.rect("wide", [10.0, 20.0, 70.0, 20.0]);
            let small = shop.rect("small", [100.0, 20.0, 10.0, 15.0]);
            shop.run("job.set_mirror", json!({ "mirror": how }));
            match way {
                "place" => assert!(matches!(place(&mut shop), Placed::Moved(_))),
                "arrange" => {
                    let reply = arrange(&mut shop);
                    assert_eq!(reply["placed"].as_array().unwrap().len(), 2, "{how}");
                }
                "beside" => {
                    shop.run(
                        "object.move",
                        json!({ "ids": [wide], "x_mm": 150.0, "y_mm": 20.0 }),
                    );
                    agent(&mut shop, "object.place_beside", json!({ "ids": [small] }));
                }
                _ => {
                    let picks = [shop.pick("Rocket", 2)];
                    let sheet = shop.join(&picks, on_the_sheet(&shop, &picks));
                    assert_eq!(sheet.placed[0].1, 2);
                    shop.s.doc_mut().document = sheet.document;
                }
            }
            clear_as_cut(&shop.s, 5.0);
        }
    }
}

/// With the whole layout mirrored a piece that stays behind would change the
/// side of the others.
#[test]
fn a_mirrored_layout_moves_whole_or_not_at_all() {
    let mut shop = beside(&[[100.0, 6.0, 100.0, 285.0]]);
    shop.rect("a", [10.0, 20.0, 80.0, 200.0]);
    shop.rect("b", [110.0, 20.0, 80.0, 200.0]);
    shop.run("job.set_mirror", json!({ "mirror": "layout" }));
    let before = design_of(&shop.s);
    let reply = arrange(&mut shop);
    assert_eq!(reply["did_not_fit"].as_array().unwrap().len(), 2);
    assert!(reply["why"].as_str().unwrap().contains("Whole layout"));
    assert!(!near_ids(&reply).is_empty());
    assert_eq!(design_of(&shop.s), before);
    // Each in its place, there is room for both.
    shop.run("job.set_mirror", json!({ "mirror": "each_group" }));
    let reply = arrange(&mut shop);
    assert_eq!(reply["placed"].as_array().unwrap().len(), 2);
    clear_as_cut(&shop.s, 5.0);
}

#[test]
fn an_object_on_a_ghost_is_named() {
    let mut shop = beside(&[[30.0, 40.0, 20.0, 10.0]]);
    let on_it = shop.rect("Fox", [35.0, 42.0, 20.0, 10.0]);
    let near = shop.rect("Owl", [30.0, 53.0, 20.0, 10.0]);
    let free = shop.rect("Bat", [130.0, 53.0, 20.0, 10.0]);
    let issues = |reply: &Value| -> Vec<Value> {
        let all = reply["issues"].as_array().unwrap().iter();
        all.filter(|i| i["code"] == "on_earlier_cut")
            .cloned()
            .collect()
    };
    let reply = agent(&mut shop, "document.check", json!({}));
    let [i] = &issues(&reply)[..] else {
        panic!("{reply}");
    };
    assert_eq!(i["severity"], "warning");
    assert_eq!(i["object_ids"], json!([on_it, near]));
    let message = i["message"].as_str().unwrap();
    assert!(
        message.contains("'Fox' and 'Owl'") && !message.contains("Bat"),
        "{message}"
    );
    // Only what was asked for.
    let only = agent(&mut shop, "document.check", json!({ "ids": [free] }));
    assert_eq!(issues(&only), [] as [Value; 0]);
    // The fix does it.
    let fix = &i["fixes"][0];
    agent(
        &mut shop,
        fix["command"].as_str().unwrap(),
        fix["args"].clone(),
    );
    let reply = agent(&mut shop, "document.check", json!({}));
    assert_eq!(issues(&reply), [] as [Value; 0]);
}

// --------------------------------------------------------------- several sheets

/// Each step has the cuts of its own sheet only.
#[test]
fn each_step_keeps_clear_of_its_own_sheet() {
    let mut shop = Shop::new(MAT);
    shop.s
        .use_transports(Box::new(crate::stored_jobs::Ends::default()));
    values(&mut shop, 1);
    colour(&mut shop, 1, Some(RED));
    shop.rect("red", [20.0, 20.0, 40.0, 40.0]);
    next_sheet(&mut shop, "adhesive-vinyl-permanent", 100.0);
    colour(&mut shop, 2, Some(BLUE));
    on(&mut shop.s);
    cut(&mut shop.s);

    fresh(&mut shop);
    colour(&mut shop, 1, Some(RED));
    let red = shop.rect("red", [100.0, 40.0, 10.0, 10.0]);
    next_sheet(&mut shop, "adhesive-vinyl-permanent", 25.0);
    colour(&mut shop, 2, Some(BLUE));
    let blue = shop.s.doc().document.objects.last().unwrap().id.0;
    active(&mut shop, 1);
    // Each lies on the cut of the other sheet, which is not there then.
    let reply = agent(
        &mut shop,
        "arrange.align",
        json!({ "ids": [red], "mode": "left" }),
    );
    assert_eq!(near_ids(&reply), [] as [u64; 0]);
    assert_eq!(place(&mut shop), Placed::Free);

    // As one block the spot is free on both sheets.
    shop.run(
        "object.move",
        json!({ "ids": [red], "x_mm": 22.0, "y_mm": 40.0 }),
    );
    shop.run(
        "object.move",
        json!({ "ids": [blue], "x_mm": 40.0, "y_mm": 40.0 }),
    );
    assert!(matches!(place(&mut shop), Placed::Moved(_)));
    for (step, id) in [(1, red), (2, blue)] {
        active(&mut shop, step);
        let taken = taken(&shop.s);
        assert_eq!(taken.len(), 1);
        assert!(nearest(&taken, at(&shop.s, id)) >= 5.0 - SLACK, "{step}");
    }
    // Packed one by one, each around its own.
    active(&mut shop, 1);
    let reply = arrange(&mut shop);
    assert_eq!(near_ids(&reply), [] as [u64; 0]);
    let corner = [red, blue].map(|id| at(&shop.s, id));
    assert!(corner.iter().any(|b| b.x0 < 20.0), "{corner:?}");
}

// ------------------------------------------------- what is known, and when it is not

/// Under the lock no file is read, and nothing is packed as if it were free.
#[test]
fn what_is_not_read_is_never_taken_for_free() {
    let mut shop = beside(&[[30.0, 40.0, 20.0, 10.0]]);
    let r = shop.rect("r", [35.0, 42.0, 20.0, 10.0]);
    let before = design_of(&shop.s);
    let refused = |s: &mut Session| {
        for (id, params) in [
            ("arrange.auto", json!({})),
            ("object.place_beside", json!({ "ids": [r] })),
            ("arrange.side_by_side", json!({ "ids": [r] })),
            ("arrange.next_to_earlier_cuts", json!({})),
        ] {
            match s.execute(id, params, Origin::User) {
                Err(CommandError::Refused(why)) => assert_eq!(why, UNREAD, "{id}"),
                other => panic!("{id}: {other:?}"),
            }
        }
    };
    refused(&mut shop.s);
    assert_eq!(design_of(&shop.s), before);
    let check = shop.run("document.check", json!({})).to_string();
    assert!(check.contains("not read yet"), "{check}");
    // An Auto-arrange group arranges, and says it.
    let made = shop.run("group.auto_arrange", json!({ "ids": [r] }));
    let said = made["earlier_cuts"]["warnings"].to_string();
    assert!(said.contains("not read yet"), "{said}");
    undo(&mut shop.s).unwrap();
    read(&mut shop.s);
    assert!(Reading::of(&shop.s, false).is_empty());
    shop.run("arrange.auto", json!({}));
    // Other ticks have to be read again.
    let sheet = key(&shop.s);
    let id = now(&shop.s).jobs[0].clone();
    pick(&mut shop.s, &sheet, &[format!("{id}#1")]);
    refused(&mut shop.s);
    // Without a tick there is nothing to read.
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    assert!(Reading::of(&shop.s, true).is_empty());
    shop.run("arrange.auto", json!({}));
}

/// Files and pages the window imports in one step are laid out around the
/// earlier cuts, and one file alone that lands on one says so.
#[test]
fn what_the_window_imports_keeps_clear() {
    let mut shop = beside(&[[6.0, 6.0, 60.0, 280.0]]);
    let folder = shop.d.out.path().to_path_buf();
    let files: Vec<Value> = (0..3)
        .map(|n| {
            let path = folder.join(format!("part-{n}.svg"));
            let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M10 10H19V19H10Z"/></svg>"#;
            std::fs::write(&path, svg).unwrap();
            json!({ "path": path })
        })
        .collect();
    let import = |shop: &mut Shop, files: &[Value]| {
        let files = json!(files);
        off_lock(shop, |s| {
            unlocked::import_side_by_side(s, None, files, Vec::new())
        })
        .unwrap_or_else(|e| panic!("{e}"))
    };
    let on_a_cut = |reply: &Value| reply["report"].to_string().contains("on_earlier_cut");
    let reply = import(&mut shop, &files);
    let ids: Vec<u64> = serde_json::from_value(reply["imported"].clone()).unwrap();
    assert_eq!(ids.len(), 3, "{reply}");
    for id in ids {
        assert!(nearest(&taken(&shop.s), at(&shop.s, id)) >= 5.0 - SLACK);
    }
    assert!(!on_a_cut(&reply), "{reply}");
    // One file stays where it says it is.
    fresh(&mut shop);
    let reply = import(&mut shop, &files[..1]);
    let id = reply["imported"][0].as_u64().unwrap();
    assert!(nearest(&taken(&shop.s), at(&shop.s, id)) < 5.0);
    assert!(on_a_cut(&reply), "{reply}");
}

/// An undo step holds the design, so what is ticked later changes nothing.
#[test]
fn undo_and_redo_give_the_same_again() {
    let mut shop = beside(&[[6.0, 6.0, 60.0, 60.0]]);
    for x in [80.0, 100.0, 120.0] {
        shop.rect("r", [x, 50.0, 15.0, 15.0]);
    }
    let start = design_of(&shop.s);
    arrange(&mut shop);
    let arranged = design_of(&shop.s);
    assert_ne!(arranged, start);
    let id = now(&shop.s).jobs[0].clone();
    std::fs::remove_file(outlines::path(shop.d.config.path(), &id).unwrap()).unwrap();
    let sheet = key(&shop.s);
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    undo(&mut shop.s).unwrap();
    assert_eq!(design_of(&shop.s), start);
    shop.run("edit.redo", json!({}));
    assert_eq!(design_of(&shop.s), arranged);
}

/// Off, without a tick and on a roll everything is as it was before.
#[test]
fn switched_off_nothing_changes() {
    let all = |shop: &mut Shop| -> (Vec<Value>, String, String) {
        for x in [35.0, 60.0, 90.0] {
            shop.rect("r", [x, 42.0, 20.0, 10.0]);
        }
        let mut replies = vec![
            arrange(shop),
            agent(shop, "object.place_beside", json!({ "ids": [1] })),
            agent(shop, "document.check", json!({})),
        ];
        assert_eq!(place(shop), Placed::Free);
        let picks = [shop.pick("Rocket", 2)];
        let options = on_the_sheet(shop, &picks);
        assert_eq!(options.earlier.boxes, [] as [Rect; 0]);
        assert_eq!(options.earlier.missing, [] as [String; 0]);
        let sheet = shop.join(&picks, options);
        let places = sheet.document.objects.iter().map(|o| o.transform);
        replies.push(json!(format!("{:?}", places.collect::<Vec<_>>())));
        let job = frozen(&shop.s);
        let steps = job.steps.iter().map(|s| &s.result.as_ref().unwrap().job);
        let bytes = format!("{:?}", steps.collect::<Vec<_>>());
        let design = format!("{:?}", shop.s.doc().document);
        (replies, bytes, design)
    };
    let never = {
        let mut shop = Shop::new(MAT);
        fresh(&mut shop);
        all(&mut shop)
    };
    for how in ["off", "no tick", "on"] {
        let mut shop = beside(&[[6.0, 6.0, 60.0, 60.0]]);
        let sheet = key(&shop.s);
        match how {
            "off" => {
                // Ticked, and its file would be missed.
                let id = now(&shop.s).jobs[0].clone();
                std::fs::remove_file(outlines::path(shop.d.config.path(), &id).unwrap()).unwrap();
                earlier::set(&mut shop.s, &sheet, false).unwrap();
                assert!(Reading::of(&shop.s, true).is_empty());
            }
            "no tick" => earlier::new_sheet(&mut shop.s, &sheet).unwrap(),
            _ => {
                let is = all_moved(&mut shop);
                assert!(is, "else the test shows nothing");
                continue;
            }
        }
        assert!(all(&mut shop) == never, "{how}");
    }
}

/// With it on the same design lies elsewhere.
fn all_moved(shop: &mut Shop) -> bool {
    let r = shop.rect("r", [35.0, 42.0, 20.0, 10.0]);
    arrange(shop);
    at(&shop.s, r).x0 > 60.0 || at(&shop.s, r).y0 > 60.0
}

#[test]
fn a_roll_has_no_earlier_cuts() {
    let mut shop = beside(&[[6.0, 6.0, 60.0, 60.0]]);
    let r = shop.rect("r", [35.0, 42.0, 20.0, 10.0]);
    shop.run("job.set_media", json!({ "id": ROLL }));
    assert!(Reading::of(&shop.s, true).is_empty());
    assert_eq!(place(&mut shop), Placed::Free);
    let reply = agent(&mut shop, "object.place_beside", json!({ "ids": [r] }));
    assert_eq!(reply.get("earlier_cuts"), None);
    // Another material is another sheet.
    shop.run("job.set_media", json!({ "id": MAT }));
    set_material(&mut shop, "copy-paper");
    assert!(Reading::of(&shop.s, true).is_empty());
    set_material(&mut shop, "adhesive-vinyl-permanent");
    assert!(!Reading::of(&shop.s, true).is_empty());
}

/// Hundreds of earlier pieces and a design of many objects: the files are read
/// once for all of them.
#[test]
fn many_pieces_are_read_once() {
    let many: Vec<[f64; 4]> = (0..200)
        .map(|i| {
            let (x, y) = (i % 20, i / 20);
            [
                8.0 + 14.0 * f64::from(x),
                8.0 + 9.0 * f64::from(y),
                6.0,
                5.0,
            ]
        })
        .collect();
    let mut shop = beside(&many);
    let ids: BTreeSet<u64> = (0..100)
        .map(|i| shop.rect("r", [10.0 + f64::from(i), 150.0, 8.0, 8.0]))
        .collect();
    read(&mut shop.s);
    assert!(
        Reading::of(&shop.s, false).is_empty(),
        "nothing is left to read"
    );
    // The file is gone: nobody looks at it again.
    let taken = taken(&shop.s);
    let id = now(&shop.s).jobs[0].clone();
    std::fs::remove_file(outlines::path(shop.d.config.path(), &id).unwrap()).unwrap();
    let reply = run(&mut shop.s, "arrange.auto", json!({ "ids": ids }));
    assert_eq!(near_ids(&reply), [] as [u64; 0]);
    let placed = reply["placed"].as_array().unwrap().iter();
    for id in placed.filter_map(Value::as_u64) {
        assert!(ids.contains(&id));
        assert!(nearest(&taken, at(&shop.s, id)) >= 5.0 - SLACK);
    }
}

// --------------------------------------------- everything else that finds a spot

/// The tiles of an offset series.
#[test]
fn an_offset_series_keeps_clear() {
    // Only a Cameo 2 that FlatCraft turns the blade for has the series.
    let d = dirs();
    host_plotter(d.config.path(), "usb-host", "silhouette-cameo-2", 0.3, 0.3);
    let s = session(&d);
    let mut shop = Shop::on(d, s, "usb-host", MAT);
    shop.s
        .use_transports(Box::new(crate::stored_jobs::Ends::default()));
    values(&mut shop, 1);
    let old = shop.rect("earlier", [20.0, 6.0, 100.0, 280.0]);
    on(&mut shop.s);
    cut(&mut shop.s);
    shop.run("object.delete", json!({ "ids": [old] }));
    let series = |s: &Session| {
        let input = calibrate::prepare(s, &[0.2, 0.3], false, Origin::Agent)?;
        calibrate::build(&input)
    };
    match series(&shop.s) {
        Err(CommandError::Refused(why)) => assert_eq!(why, UNREAD),
        other => panic!("{:?}", other.map(|s| s.tiles.len())),
    }
    read(&mut shop.s);
    let taken = taken(&shop.s);
    let tiles = series(&shop.s).unwrap().tiles;
    assert_eq!(tiles.len(), 2);
    for tile in &tiles {
        for line in &tile.plan.toolpaths {
            let gap = nearest(&taken, bounds(line));
            assert!(gap >= 5.0 - SLACK, "{gap}");
        }
    }
}

#[test]
fn a_test_pattern_on_a_free_spot_keeps_clear() {
    let mut shop = beside(&[[6.0, 6.0, 80.0, 280.0]]);
    let spot = json!({ "preset": "peel_test", "place": "free_spot" });
    let reply = agent(&mut shop, "tools.test_patterns", spot);
    assert_eq!(near_ids(&reply), [] as [u64; 0]);
    let id = shop.s.doc().document.objects[0].id.0;
    assert!(nearest(&taken(&shop.s), at(&shop.s, id)) >= 5.0 - SLACK);
}

/// An agent cuts designs of the cut list.
#[test]
fn cut_together_goes_around_them() {
    let mut shop = beside(&[[6.0, 6.0, 285.0, 180.0]]);
    shop.s.has_ui = true;
    shop.rect("a", [120.0, 220.0, 80.0, 70.0]);
    let id = shop.pick("Rocket", 9).entry.id.0;
    let cut = json!({ "entries": [{ "id": id, "count": 9 }] });
    let sheet = key(&shop.s);

    // Another job is ticked while it packs: nothing is sent.
    let (other, times) = (Mutex::new(window(&shop)), AtomicUsize::new(0));
    let before = shop.s.jobs.jobs().len();
    let at = sheet.clone();
    shop.s.unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        if id == "cut_list.cut_together" && times.fetch_add(1, Ordering::SeqCst) == 0 {
            earlier::new_sheet(&mut other.lock().unwrap(), &at).unwrap();
        }
    })));
    let ticked = now(&shop.s).jobs;
    let changed = "What is set for earlier cuts changed while the designs were packed";
    let refused = off_lock(&mut shop, |s| {
        unlocked::execute(s, "cut_list.cut_together", cut.clone(), Origin::Agent)
    });
    match refused {
        Err(CommandError::Refused(why)) => assert!(why.contains(changed), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(shop.s.jobs.jobs().len(), before);
    shop.s.unlocked_hook = None;

    pick(&mut shop.s, &sheet, &ticked);
    let made = agent(&mut shop, "cut_list.cut_together", cut);
    assert_eq!(made["placed"][0]["count"], 3, "{made}");
    assert_eq!(made["left"][0]["count"], 6, "{made}");
    assert_eq!(made["earlier_cuts"]["distance_mm"], 5.0);
}
