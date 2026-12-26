//! `arrange.side_by_side` beside a design that is already on the mat: the
//! files lie in reading order in the free space, and only what finds none
//! goes on below.

use crate::common;

use common::*;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::Session;
use flatcraft_engine::commands::{arrange_bounds, knife_of};
use kurbo::Rect;
use serde_json::json;

const CAMEO: &str = "silhouette-cameo-2";
const GAP: f64 = 5.0;

/// A session on a mat of 100 x 100 mm: its cutting area is 5 to 95 mm.
fn small_mat(d: &Dirs) -> Session {
    let mut s = session(d);
    let mut p = s.profiles.plotter(CAMEO).unwrap();
    p.id = "small-mats".into();
    for m in &mut p.media {
        (m.width_mm, m.height_mm) = (100.0, 100.0);
        (m.grid.width_mm, m.grid.height_mm) = (100.0, 100.0);
        m.calibrated = false;
    }
    s.profiles.save_user_plotter(&p, CAMEO).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": "small-mats" }));
    s
}

/// A `w` x `h` mm rectangle with its top left at (x, y).
fn rect(s: &mut Session, (x, y): (f64, f64), (w, h): (f64, f64)) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M 0 0 H {w} V {h} H 0 Z"/></svg>"#
    );
    let made = run(s, "object.import_svg", json!({ "svg": svg, "name": "r" }));
    let id = made["id"].as_u64().unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

/// Files of these sizes, all at the top left, as an import may leave them.
fn files(s: &mut Session, sizes: &[(f64, f64)]) -> Vec<u64> {
    sizes.iter().map(|z| rect(s, (5.0, 5.0), *z)).collect()
}

fn bounds(s: &Session, id: u64) -> Rect {
    let o = s.doc().document.get(ObjectId(id)).unwrap();
    arrange_bounds(o, knife_of(s)).unwrap()
}

/// Arranges `ids` and says where the top left of each is, in whole mm.
fn places(s: &mut Session, ids: &[u64]) -> Vec<(i64, i64)> {
    run(s, "arrange.side_by_side", json!({ "ids": ids }));
    ids.iter()
        .map(|id| {
            let b = bounds(s, *id);
            let at = (b.x0.round(), b.y0.round());
            assert!((b.x0 - at.0).abs() < 1e-3 && (b.y0 - at.1).abs() < 1e-3);
            (at.0 as i64, at.1 as i64)
        })
        .collect()
}

fn assert_apart(s: &Session, ids: &[u64]) {
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            let (p, q) = (bounds(s, *a), bounds(s, *b));
            let gap = (q.x0 - p.x1)
                .max(p.x0 - q.x1)
                .max(q.y0 - p.y1)
                .max(p.y0 - q.y1);
            assert!(gap >= GAP - 1e-4, "{p:?} and {q:?} are {gap} mm apart");
        }
    }
}

const SMALL: (f64, f64) = (20.0, 20.0);

#[test]
fn files_go_beside_a_design_at_the_top_left() {
    let d = dirs();
    let mut s = small_mat(&d);
    let design = rect(&mut s, (5.0, 5.0), (30.0, 30.0));
    let mut ids = files(&mut s, &[SMALL; 5]);
    assert_eq!(
        places(&mut s, &ids),
        [(40, 5), (65, 5), (40, 30), (65, 30), (5, 55)]
    );
    assert_eq!(bounds(&s, design).x0.round(), 5.0);
    ids.push(design);
    assert_apart(&s, &ids);
}

/// A row goes on behind the design. The last file finds the gap under it,
/// though a row further down was begun.
#[test]
fn files_go_around_a_design_in_the_middle() {
    let d = dirs();
    let mut s = small_mat(&d);
    let design = rect(&mut s, (40.0, 40.0), SMALL);
    let mut ids = files(&mut s, &[SMALL; 8]);
    assert_eq!(
        places(&mut s, &ids),
        [
            (5, 5),
            (30, 5),
            (55, 5),
            (5, 30),
            (65, 30),
            (5, 55),
            (65, 55),
            (30, 65)
        ]
    );
    ids.push(design);
    assert_apart(&s, &ids);
}

#[test]
fn files_go_below_a_design_over_the_full_width() {
    let d = dirs();
    let mut s = small_mat(&d);
    rect(&mut s, (5.0, 5.0), (90.0, 20.0));
    let ids = files(&mut s, &[SMALL; 4]);
    assert_eq!(places(&mut s, &ids), [(5, 30), (30, 30), (55, 30), (5, 55)]);
}

#[test]
fn a_hidden_object_takes_no_place() {
    let d = dirs();
    let mut s = small_mat(&d);
    let hidden = rect(&mut s, (5.0, 5.0), (30.0, 30.0));
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [hidden], "visible": false }),
    );
    let ids = files(&mut s, &[SMALL; 4]);
    assert_eq!(places(&mut s, &ids), [(5, 5), (30, 5), (55, 5), (5, 30)]);
}

/// Every step shares the places of the one mat, as for Place beside the
/// design, also with a material of its own and hidden in the step list.
#[test]
fn an_object_of_another_step_takes_its_place() {
    let d = dirs();
    let mut s = small_mat(&d);
    let design = rect(&mut s, (5.0, 5.0), (30.0, 30.0));
    let step = run(
        &mut s,
        "steps.add",
        json!({ "material_id": "cardstock-light" }),
    );
    let step = step["id"].as_u64().unwrap();
    let ids = files(&mut s, &[SMALL; 2]);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": ids, "step": step }),
    );
    assert_ne!(
        s.doc().document.get(ObjectId(design)).unwrap().step,
        s.doc().document.get(ObjectId(ids[0])).unwrap().step
    );
    assert_eq!(places(&mut s, &ids), [(40, 5), (65, 5)]);
}

/// The first file is too tall for what is free: it goes on below, and the
/// next one still gets a place on the mat.
#[test]
fn a_file_larger_than_the_free_space_goes_on_below() {
    let d = dirs();
    let mut s = small_mat(&d);
    let design = rect(&mut s, (5.0, 5.0), (90.0, 50.0));
    let mut ids = files(&mut s, &[(40.0, 60.0), SMALL]);
    assert_eq!(places(&mut s, &ids), [(5, 60), (50, 60)]);
    ids.push(design);
    assert_apart(&s, &ids);
}

/// A full mat: rows below it, and never on an object that lies there.
#[test]
fn rows_below_the_mat_keep_clear_of_what_lies_there() {
    let d = dirs();
    let mut s = small_mat(&d);
    let full = rect(&mut s, (5.0, 5.0), (90.0, 90.0));
    let parked = rect(&mut s, (5.0, 100.0), (30.0, 10.0));
    let mut ids = files(&mut s, &[SMALL; 3]);
    assert_eq!(places(&mut s, &ids), [(40, 100), (65, 100), (5, 125)]);
    ids.extend([full, parked]);
    assert_apart(&s, &ids);
}

#[test]
fn a_roll_has_the_length_below_the_design() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "jinka-xl-pro-721" }),
    );
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
    let design = rect(&mut s, (20.0, 20.0), (150.0, 700.0));
    let mut ids = files(&mut s, &[(60.0, 60.0); 4]);
    let at = places(&mut s, &ids);
    assert!(at.iter().all(|p| p.1 >= 725), "{at:?}");
    assert_eq!(at[0].1, at[1].1, "{at:?}");
    ids.push(design);
    assert_apart(&s, &ids);
}

/// The frame of an Auto-arrange group that arranges around other objects is
/// taken, also where none of its objects lies.
#[test]
fn a_frame_is_taken_as_place_beside_takes_it() {
    let d = dirs();
    let mut s = small_mat(&d);
    let member = rect(&mut s, (5.0, 5.0), (10.0, 10.0));
    run(
        &mut s,
        "group.auto_arrange",
        json!({ "ids": [member], "frame": { "x": 5.0, "y": 5.0, "w": 35.0, "h": 40.0 }, "around_others": true }),
    );
    let member_at = bounds(&s, member);
    let ids = files(&mut s, &[SMALL; 2]);
    assert_eq!(places(&mut s, &ids), [(45, 5), (70, 5)]);
    assert_eq!(bounds(&s, member), member_at, "the group stays as it was");
}

/// A plain group is taken where its objects are, not between them.
#[test]
fn a_file_goes_between_the_objects_of_a_group() {
    let d = dirs();
    let mut s = small_mat(&d);
    let two = [(5.0, 5.0), (70.0, 5.0)].map(|at| rect(&mut s, at, SMALL));
    run(&mut s, "object.group", json!({ "ids": two }));
    let ids = files(&mut s, &[SMALL; 2]);
    assert_eq!(places(&mut s, &ids), [(30, 5), (5, 30)]);
}

/// A projection follows its original, so it is in nobody's way.
#[test]
fn a_projection_of_a_file_is_no_other_object() {
    let d = dirs();
    let mut s = small_mat(&d);
    let ids = files(&mut s, &[SMALL; 2]);
    let step = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(
        &mut s,
        "object.project",
        json!({ "ids": [ids[0]], "step": step }),
    );
    assert_eq!(places(&mut s, &ids), [(5, 5), (30, 5)]);
}

#[test]
fn one_undo_gives_every_file_its_place_back() {
    let d = dirs();
    let mut s = small_mat(&d);
    let mut all = vec![rect(&mut s, (40.0, 40.0), SMALL)];
    let ids = files(&mut s, &[SMALL, (40.0, 60.0), SMALL]);
    all.extend(&ids);
    let before: Vec<Rect> = all.iter().map(|id| bounds(&s, *id)).collect();
    let steps = s.doc().undo.undo_len();
    places(&mut s, &ids);
    assert_apart(&s, &all);
    assert_eq!(s.doc().undo.undo_len(), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    let after: Vec<Rect> = all.iter().map(|id| bounds(&s, *id)).collect();
    assert_eq!(after, before);
}
