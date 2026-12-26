//! The follow pass: a rigid move of the sources carries the outline, any
//! other change rebuilds it, and an outline whose last source is gone
//! becomes a plain shape.

use crate::common;

use std::sync::Arc;

use common::run;
use flatcraft_core::document::{ObjectId, Source};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::offset::{Basis, Corners, Offset, OffsetSource, Side};
use flatcraft_engine::offset::{Params, input_of, outline};
use flatcraft_engine::session::{Origin, Session};
use serde_json::json;

/// Imports a square `size` mm wide and puts it at `x`, `y`.
fn square(s: &mut Session, name: &str, size: f64, x: f64, y: f64) -> u64 {
    let body = format!(r#"<rect x="0" y="0" width="{size}" height="{size}"/>"#);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{size}mm" height="{size}mm" viewBox="0 0 {size} {size}">{body}</svg>"#
    );
    let id = run(s, "object.import_svg", json!({ "name": name, "svg": svg }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

/// Puts a linked outline on `ids` straight into the document and runs a
/// no-op command so the follow pass builds it.
fn outline_of(s: &mut Session, ids: &[u64], d: f64, side: Side) -> u64 {
    let doc = &mut s.doc_mut().document;
    let id = doc.add(
        "outline".into(),
        Source::Svg {
            name: "offset.svg".into(),
            bytes: Arc::from(vec![]),
        },
        vec![],
    );
    doc.get_mut(id).unwrap().offset = Some(Offset {
        sources: ids
            .iter()
            .map(|i| OffsetSource {
                object: ObjectId(*i),
            })
            .collect(),
        distance_mm: d,
        side,
        corners: Corners::Round,
        ends: None,
        fill_holes: true,
        cut_original: false,
        basis: Basis::default(),
    });
    run(s, "object.rename", json!({ "id": id.0, "name": "outline" }));
    id.0
}

fn geometry(s: &Session, id: u64) -> Arc<Vec<CutPath>> {
    s.doc().document.get(ObjectId(id)).unwrap().geometry.clone()
}

fn placed_box(s: &Session, id: u64) -> kurbo::Rect {
    flatcraft_engine::cutgeom::cut_bounds(
        s.doc().document.get(ObjectId(id)).unwrap(),
        Default::default(),
    )
    .unwrap()
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

#[test]
fn move_rotate_and_mirror_carry_the_outline_without_a_rebuild() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = outline_of(&mut s, &[a], 3.0, Side::Outside);
    let g = geometry(&s, o);
    for (cmd, p) in [
        (
            "object.move",
            json!({ "ids": [a], "dx_mm": 12.5, "dy_mm": -4.0 }),
        ),
        ("object.rotate", json!({ "ids": [a], "degrees": 33.0 })),
        ("object.mirror", json!({ "ids": [a], "axis": "horizontal" })),
    ] {
        run(&mut s, cmd, p);
        assert!(
            Arc::ptr_eq(&g, &geometry(&s, o)),
            "{cmd} rebuilt the outline"
        );
        let (src, out) = (placed_box(&s, a), placed_box(&s, o));
        assert!(
            (src.center() - out.center()).hypot() < 1e-6,
            "{cmd}: {src:?} {out:?}"
        );
    }
}

#[test]
fn scale_retrace_and_cut_options_rebuild_it() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = outline_of(&mut s, &[a], 3.0, Side::Outside);
    let g = geometry(&s, o);
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 2.0 }));
    assert!(!Arc::ptr_eq(&g, &geometry(&s, o)));
    let b = placed_box(&s, o);
    assert!(
        (b.width() - 46.0).abs() < 0.02,
        "the distance stays 3 mm at any scale: {b:?}"
    );
    let g = geometry(&s, o);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [a], "mode": "all_lines" }),
    );
    assert!(!Arc::ptr_eq(&g, &geometry(&s, o)));
}

#[test]
fn a_hundred_turns_and_flips_leave_no_drift() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = outline_of(&mut s, &[a], 3.0, Side::Outside);
    for k in 0..100 {
        run(
            &mut s,
            "object.rotate",
            json!({ "ids": [a], "degrees": 7.3 + k as f64 }),
        );
        run(
            &mut s,
            "object.move",
            json!({ "ids": [a], "dx_mm": 0.37, "dy_mm": -0.11 }),
        );
        if k % 7 == 0 {
            run(
                &mut s,
                "object.mirror",
                json!({ "ids": [a], "axis": "vertical" }),
            );
        }
    }
    let carried = placed_box(&s, o);
    let centre = placed_box(&s, a).center();
    assert!(
        (carried.center() - centre).hypot() < 1e-6,
        "{carried:?} {centre:?}"
    );
    // A fresh build from the source as it is now.
    let doc = &s.doc().document;
    let src = doc.get(ObjectId(a)).unwrap();
    let fresh = outline(&input_of(
        &[src],
        Params {
            distance_mm: 3.0,
            side: Side::Outside,
            corners: Corners::Round,
            ends: None,
            fill_holes: true,
        },
    ));
    let f = fresh.bounds().unwrap();
    for (x, y) in [
        (carried.x0, f.x0),
        (carried.y0, f.y0),
        (carried.x1, f.x1),
        (carried.y1, f.y1),
    ] {
        assert!((x - y).abs() < 0.02, "{carried:?} {f:?}");
    }
}

#[test]
fn sources_of_one_outline_moved_apart_rebuild_it() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    let o = outline_of(&mut s, &[a, b], 3.0, Side::Outside);
    let g = geometry(&s, o);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a, b], "dx_mm": 5.0 }),
    );
    assert!(Arc::ptr_eq(&g, &geometry(&s, o)), "moved together: carried");
    run(&mut s, "object.move", json!({ "ids": [b], "dx_mm": 5.0 }));
    assert!(!Arc::ptr_eq(&g, &geometry(&s, o)), "moved apart: rebuilt");
}

#[test]
fn deleting_sources_rebuilds_then_detaches_in_the_same_step() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    let o = outline_of(&mut s, &[a, b], 3.0, Side::Outside);
    let g = geometry(&s, o);
    run(&mut s, "object.delete", json!({ "ids": [b] }));
    let doc = &s.doc().document;
    assert_eq!(
        doc.get(ObjectId(o))
            .unwrap()
            .offset
            .as_ref()
            .unwrap()
            .source_ids(),
        vec![ObjectId(a)]
    );
    assert!(!Arc::ptr_eq(&g, &geometry(&s, o)), "rebuilt around a alone");
    let placed = placed_box(&s, o);
    let undo = undo_len(&s);
    let r = run(&mut s, "object.delete", json!({ "ids": [a] }));
    assert_eq!(r["detached_outlines"], json!([o]));
    assert!(
        s.doc().document.get(ObjectId(o)).unwrap().offset.is_none(),
        "a plain shape now"
    );
    let now = placed_box(&s, o);
    for (x, y) in [
        (now.x0, placed.x0),
        (now.y0, placed.y0),
        (now.x1, placed.x1),
        (now.y1, placed.y1),
    ] {
        assert!(
            (x - y).abs() < 1e-9,
            "it stays in place: {now:?} {placed:?}"
        );
    }
    let plain = s.doc().document.get(ObjectId(o)).unwrap();
    assert_eq!(
        plain.frame.origin(),
        kurbo::Point::ZERO,
        "re-based to its cache SVG"
    );
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    run(&mut s, "edit.undo", json!({}));
    assert!(
        s.doc().document.get(ObjectId(o)).unwrap().offset.is_some(),
        "undo links it again"
    );
    let r = run(&mut s, "edit.redo", json!({}));
    assert!(
        s.doc().document.get(ObjectId(o)).unwrap().offset.is_none(),
        "redo detaches it again: {r}"
    );
    let again = placed_box(&s, o);
    assert!(
        (again.center() - placed.center()).hypot() < 1e-9,
        "{again:?}"
    );
}

/// An outline that vanished (Inside, deeper than the shape) keeps the
/// transform last written: a rigid move of its source leaves it alone, and
/// a move of the outline itself is put back.
#[test]
fn a_vanished_outline_keeps_its_transform() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 50.0, 50.0);
    let o = outline_of(&mut s, &[a], 6.0, Side::Inside);
    let t = s.doc().document.get(ObjectId(o)).unwrap().transform;
    assert!(geometry(&s, o).is_empty(), "nothing is left inside");
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 4.0 }));
    assert_eq!(s.doc().document.get(ObjectId(o)).unwrap().transform, t);
    run(&mut s, "object.move", json!({ "ids": [o], "dx_mm": 4.0 }));
    assert_eq!(s.doc().document.get(ObjectId(o)).unwrap().transform, t);
}

#[test]
fn a_command_without_a_detach_has_no_detached_outlines() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    outline_of(&mut s, &[a], 3.0, Side::Outside);
    let r = run(&mut s, "object.delete", json!({ "ids": [b] }));
    assert!(r.get("detached_outlines").is_none(), "{r}");
}

#[test]
fn an_agent_command_follows_the_same_way() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = outline_of(&mut s, &[a], 3.0, Side::Outside);
    s.execute(
        "object.move",
        json!({ "ids": [a], "dx_mm": 9.0 }),
        Origin::Agent,
    )
    .unwrap();
    assert!((placed_box(&s, a).center() - placed_box(&s, o).center()).hypot() < 1e-6);
}

#[test]
fn an_off_lock_retrace_brings_the_outline_along() {
    let d = common::dirs();
    let s = std::sync::Arc::new(std::sync::Mutex::new(common::session(&d)));
    let pic = {
        let mut g = s.lock().unwrap();
        let case = flatcraft_engine::bench::case(flatcraft_engine::bench::DENSE_TRACE).unwrap();
        (case.build)(&mut g);
        g.doc().document.objects.last().unwrap().id.0
    };
    let o = outline_of(&mut s.lock().unwrap(), &[pic], 2.0, Side::Outside);
    let before = geometry(&s.lock().unwrap(), o);
    flatcraft_engine::unlocked::execute(
        &s,
        "object.retrace",
        json!({ "id": pic, "settings": { "threshold": 100 } }),
        Origin::Agent,
    )
    .unwrap();
    let g = s.lock().unwrap();
    assert!(
        !Arc::ptr_eq(&before, &geometry(&g, o)),
        "rebuilt from the new trace"
    );
    assert_eq!(
        undo_len(&g),
        2,
        "the outline's build and the retrace: no extra step"
    );
}

/// A source that was turned: its placement times its inverse is not
/// exactly the identity, so a command that changes nothing must not
/// rewrite the outline either (no undo step, and no change under a
/// command that says it changed nothing).
#[test]
fn a_command_that_changes_nothing_leaves_a_turned_outline_alone() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 33.0 }),
    );
    let o = outline_of(&mut s, &[a], 3.0, Side::Outside);
    let undo = undo_len(&s);
    run(
        &mut s,
        "object.rename",
        json!({ "id": o, "name": "outline" }),
    );
    assert_eq!(undo_len(&s), undo, "a rename to the same name");
    // `object.reload` of an object without a file says it changed nothing.
    run(&mut s, "object.reload", json!({ "ids": [a] }));
    assert_eq!(undo_len(&s), undo, "a reload with nothing to read");
    let same = json!({ "id": o, "distance_mm": 3.0, "side": "outside", "corners": "round", "fill_holes": true, "cut_original": false });
    run(&mut s, "object.set_offset", same.clone());
    assert_eq!(
        undo_len(&s),
        undo,
        "object.set_offset with the stored values"
    );
    // After a carry too.
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 11.0 }),
    );
    let undo = undo_len(&s);
    run(&mut s, "object.reload", json!({ "ids": [a] }));
    run(
        &mut s,
        "object.rename",
        json!({ "id": o, "name": "outline" }),
    );
    run(&mut s, "object.set_offset", same);
    assert_eq!(undo_len(&s), undo);
}

#[test]
fn an_outline_moved_by_itself_goes_back_around_its_source() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 20.0 }),
    );
    let o = outline_of(&mut s, &[a], 3.0, Side::Outside);
    let g = geometry(&s, o);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 7.0 }));
    run(&mut s, "object.move", json!({ "ids": [o], "dx_mm": 5.0 }));
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [o], "degrees": 15.0 }),
    );
    assert!(Arc::ptr_eq(&g, &geometry(&s, o)), "carried, not rebuilt");
    assert!((placed_box(&s, a).center() - placed_box(&s, o).center()).hypot() < 1e-6);
}

#[test]
fn links_name_the_sources_and_the_outlines() {
    use flatcraft_engine::offset::links::{linked, outlines_of, sources_of};
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 10.0, 0.0, 0.0);
    let b = square(&mut s, "b", 10.0, 30.0, 0.0);
    let o = outline_of(&mut s, &[b, a], 3.0, Side::Outside);
    let p = outline_of(&mut s, &[a], 6.0, Side::Outside);
    let doc = &s.doc().document;
    assert!(linked(doc, ObjectId(o)) && linked(doc, ObjectId(p)));
    assert!(!linked(doc, ObjectId(a)) && !linked(doc, ObjectId(999)));
    let ids: Vec<u64> = sources_of(doc, doc.get(ObjectId(o)).unwrap())
        .iter()
        .map(|x| x.id.0)
        .collect();
    assert_eq!(ids, vec![b, a], "in listed order");
    assert_eq!(
        outlines_of(doc, ObjectId(a)),
        vec![ObjectId(o), ObjectId(p)]
    );
    assert_eq!(outlines_of(doc, ObjectId(b)), vec![ObjectId(o)]);
    assert!(outlines_of(doc, ObjectId(o)).is_empty());
}

/// The source moves while the retrace runs off the lock: the retrace is
/// replayed on the document as it is now, and the outline is built
/// around the new trace where the source is now.
#[test]
fn a_retrace_replayed_after_a_move_brings_the_outline_along() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let d = common::dirs();
    let s = std::sync::Arc::new(std::sync::Mutex::new(common::session(&d)));
    let pic = {
        let mut g = s.lock().unwrap();
        let case = flatcraft_engine::bench::case(flatcraft_engine::bench::DENSE_TRACE).unwrap();
        (case.build)(&mut g);
        g.doc().document.objects.last().unwrap().id.0
    };
    let o = outline_of(&mut s.lock().unwrap(), &[pic], 2.0, Side::Outside);
    let before = geometry(&s.lock().unwrap(), o);
    let tries = std::sync::Arc::new(AtomicUsize::new(0));
    let (t, weak) = (tries.clone(), std::sync::Arc::downgrade(&s));
    s.lock().unwrap().unlocked_hook = Some(flatcraft_engine::session::UnlockedHook(
        std::sync::Arc::new(move |_: &str| {
            if t.fetch_add(1, Ordering::SeqCst) == 0
                && let Some(s) = weak.upgrade()
            {
                run(
                    &mut s.lock().unwrap(),
                    "object.move",
                    json!({ "ids": [pic], "dx_mm": 15.0 }),
                );
            }
        }),
    ));
    flatcraft_engine::unlocked::execute(
        &s,
        "object.retrace",
        json!({ "id": pic, "settings": { "threshold": 100 } }),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(tries.load(Ordering::SeqCst), 1, "replayed, not tried again");
    let g = s.lock().unwrap();
    assert!(
        !Arc::ptr_eq(&before, &geometry(&g, o)),
        "rebuilt from the new trace"
    );
    let (src, out) = (placed_box(&g, pic), placed_box(&g, o));
    assert!(
        (src.center() - out.center()).hypot() < 0.02,
        "{src:?} {out:?}"
    );
    assert_eq!(
        undo_len(&g),
        3,
        "the outline's build, the move and the retrace"
    );
}

fn transform(s: &Session, id: u64) -> flatcraft_core::transform::Transform {
    s.doc().document.get(ObjectId(id)).unwrap().transform
}

fn offset(s: &mut Session, ids: &[u64], d: f64) -> u64 {
    run(s, "object.offset", json!({ "ids": ids, "distance_mm": d }))["created"][0]
        .as_u64()
        .unwrap()
}

#[test]
fn each_command_on_the_outline_moves_its_sources_and_never_the_outline_alone() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = offset(&mut s, &[a], 3.0);
    for (cmd, p) in [
        (
            "object.move",
            json!({ "ids": [o], "x_mm": 100.0, "y_mm": 40.0 }),
        ),
        ("object.rotate", json!({ "ids": [o], "degrees": 45.0 })),
        ("object.mirror", json!({ "ids": [o], "axis": "horizontal" })),
        ("object.scale", json!({ "ids": [o], "factor": 1.5 })),
        (
            "arrange.align",
            json!({ "ids": [o], "mode": "left", "relative_to": "cutting_area" }),
        ),
        ("arrange.auto", json!({ "ids": [o] })),
    ] {
        let src_before = transform(&s, a);
        run(&mut s, cmd, p);
        let (src, out) = (placed_box(&s, a), placed_box(&s, o));
        assert!(
            (src.center() - out.center()).hypot() < 0.05,
            "{cmd}: the outline stays around its source: {src:?} {out:?}"
        );
        assert!(transform(&s, a) != src_before, "{cmd} moved the source");
    }
    // Absolute move: the outline's box lands where asked.
    run(
        &mut s,
        "object.move",
        json!({ "ids": [o], "x_mm": 30.0, "y_mm": 30.0 }),
    );
    let b = placed_box(&s, o);
    assert!(
        (b.x0 - 30.0).abs() < 1e-6 && (b.y0 - 30.0).abs() < 1e-6,
        "{b:?}"
    );
}

#[test]
fn align_and_auto_arrange_take_an_outline_and_its_source_as_one() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = offset(&mut s, &[a], 3.0);
    let c = square(&mut s, "c", 10.0, 120.0, 80.0);
    run(
        &mut s,
        "arrange.align",
        json!({ "ids": [a, o, c], "mode": "left" }),
    );
    assert!(
        (placed_box(&s, o).x0 - placed_box(&s, c).x0).abs() < 1e-6,
        "the outline's box lines up"
    );
    let r = run(
        &mut s,
        "arrange.auto",
        json!({ "ids": [a, o, c], "spacing_mm": 5 }),
    );
    assert_eq!(r["did_not_fit"], json!([]));
    let (ob, cb) = (placed_box(&s, o), placed_box(&s, c));
    assert!(
        ob.intersect(cb).area() <= 0.0,
        "packed by the outline's box: {ob:?} {cb:?}"
    );
}

#[test]
fn distribute_spreads_an_outline_by_moving_its_source() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let left = square(&mut s, "left", 10.0, 20.0, 50.0);
    let a = square(&mut s, "a", 20.0, 40.0, 50.0);
    let o = offset(&mut s, &[a], 3.0);
    let right = square(&mut s, "right", 10.0, 150.0, 50.0);
    run(
        &mut s,
        "arrange.distribute",
        json!({ "ids": [left, o, right], "axis": "horizontal" }),
    );
    let (l, ob, r) = (
        placed_box(&s, left),
        placed_box(&s, o),
        placed_box(&s, right),
    );
    assert!(
        ((ob.x0 - l.x1) - (r.x0 - ob.x1)).abs() < 1e-6,
        "equal gaps to the outline's box: {l:?} {ob:?} {r:?}"
    );
    let src = placed_box(&s, a);
    assert!((src.center() - ob.center()).hypot() < 1e-6);
}

#[test]
fn layered_outlines_of_one_source_move_it_once() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o1 = offset(&mut s, &[a], 3.0);
    let o2 = offset(&mut s, &[a], 6.0);
    let c = square(&mut s, "c", 10.0, 120.0, 80.0);
    run(
        &mut s,
        "arrange.align",
        json!({ "ids": [o1, o2, c], "mode": "right" }),
    );
    let (b2, cb) = (placed_box(&s, o2), placed_box(&s, c));
    assert!((b2.x1 - cb.x1).abs() < 1e-6, "{b2:?} {cb:?}");
    let before = transform(&s, a);
    let r = run(
        &mut s,
        "arrange.auto",
        json!({ "ids": [o1, o2, c], "spacing_mm": 5 }),
    );
    assert_eq!(r["did_not_fit"], json!([]));
    assert!(transform(&s, a) != before, "the source packed");
    let (src, b1, b2, cb) = (
        placed_box(&s, a),
        placed_box(&s, o1),
        placed_box(&s, o2),
        placed_box(&s, c),
    );
    assert!((src.center() - b1.center()).hypot() < 1e-6);
    assert!((src.center() - b2.center()).hypot() < 1e-6);
    assert!(b2.intersect(cb).area() <= 0.0, "{b2:?} {cb:?}");
}

#[test]
fn an_absolute_angle_on_the_outline_turns_its_source_by_the_difference() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [a], "degrees": 30.0 }),
    );
    let o = offset(&mut s, &[a], 3.0);
    assert!(transform(&s, o).rotation_deg.abs() < 1e-9);
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [o], "angle_deg": 40.0 }),
    );
    assert!((transform(&s, a).rotation_deg - 70.0).abs() < 1e-9);
    assert!((transform(&s, o).rotation_deg - 40.0).abs() < 1e-6);
    let (src, out) = (placed_box(&s, a), placed_box(&s, o));
    assert!((src.center() - out.center()).hypot() < 1e-6);
}

#[test]
fn mirrored_on_the_outline_flips_its_source_once() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = offset(&mut s, &[a], 3.0);
    let p = json!({ "ids": [o], "axis": "horizontal", "mirrored": true });
    run(&mut s, "object.mirror", p.clone());
    assert!(transform(&s, a).mirror);
    assert!(transform(&s, o).mirror, "the outline shows the flip");
    let steps = undo_len(&s);
    run(&mut s, "object.mirror", p);
    assert!(transform(&s, a).mirror, "a second run changes nothing");
    assert_eq!(undo_len(&s), steps);
}

#[test]
fn delete_and_rename_of_the_outline_act_on_the_outline() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = offset(&mut s, &[a], 3.0);
    run(
        &mut s,
        "object.rename",
        json!({ "id": o, "name": "border" }),
    );
    let doc = &s.doc().document;
    assert_eq!(doc.get(ObjectId(o)).unwrap().name, "border");
    assert_eq!(doc.get(ObjectId(a)).unwrap().name, "a");
    run(&mut s, "object.delete", json!({ "ids": [o] }));
    assert!(s.doc().document.get(ObjectId(a)).is_some());
    assert!(s.doc().document.get(ObjectId(o)).is_none());
}

/// Imports a `w` x `h` rectangle with its top-left at `x`, `y`.
fn rect(s: &mut Session, w: f64, h: f64, x: f64, y: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="400mm" height="400mm" viewBox="0 0 400 400"><rect x="0" y="0" width="{w}" height="{h}"/></svg>"#
    );
    let id = run(
        s,
        "object.import_svg",
        json!({ "name": "rect", "svg": svg }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn shown_box(s: &Session, ids: &[u64]) -> kurbo::Rect {
    ids.iter()
        .map(|i| placed_box(s, *i))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn group(s: &mut Session, ids: &[u64]) -> u64 {
    run(s, "object.group", json!({ "ids": ids }))["group_id"]
        .as_u64()
        .unwrap()
}

#[test]
fn a_scale_gives_the_shown_box_the_size_asked_for() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let b = square(&mut s, "b", 10.0, 55.0, 55.0);
    let g = group(&mut s, &[a, b]);
    let o = offset(&mut s, &[g], 3.0);
    let ob = placed_box(&s, o);
    assert!((ob.width() - 26.0).abs() < 0.01, "W shows 26: {ob:?}");
    let centre = ob.center();
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [g], "width_mm": 100.0 }),
    );
    let ob = placed_box(&s, o);
    assert!((ob.width() - 100.0).abs() < 0.01, "{ob:?}");
    assert!((ob.height() - 100.0).abs() < 0.01, "{ob:?}");
    assert!((ob.center() - centre).hypot() < 0.01, "the anchor stays");
    run(&mut s, "object.scale", json!({ "ids": [g], "factor": 0.5 }));
    let ob = placed_box(&s, o);
    assert!((ob.width() - 50.0).abs() < 0.01, "{ob:?}");
    assert!((ob.height() - 50.0).abs() < 0.01, "{ob:?}");
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [g], "width_mm": 60.0, "height_mm": 40.0, "keep_aspect": false }),
    );
    let ob = placed_box(&s, o);
    assert!((ob.width() - 60.0).abs() < 0.01, "{ob:?}");
    assert!((ob.height() - 40.0).abs() < 0.01, "{ob:?}");
    // The top-left anchor keeps the shown top-left corner; a factor fits
    // the shown box inside twice its size.
    let corner = (ob.x0, ob.y0);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [o], "factor": 2.0, "anchor": "top_left" }),
    );
    let ob = placed_box(&s, o);
    assert!((ob.width() - 120.0).abs() < 0.01, "{ob:?}");
    assert!(ob.height() <= 80.0 + 0.01, "{ob:?}");
    assert!((ob.x0 - corner.0).abs() < 0.01 && (ob.y0 - corner.1).abs() < 0.01);
}

#[test]
fn a_scale_of_a_selection_with_an_outline_sizes_the_shown_box() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = offset(&mut s, &[a], 3.0);
    let c = square(&mut s, "c", 10.0, 100.0, 60.0);
    let before = shown_box(&s, &[o, c]);
    assert!((before.width() - 63.0).abs() < 0.01, "{before:?}");
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [o, c], "group": true, "width_mm": 150.0 }),
    );
    let after = shown_box(&s, &[o, c]);
    assert!((after.width() - 150.0).abs() < 0.01, "{after:?}");
    assert!((after.center() - before.center()).hypot() < 0.01);
}

#[test]
fn a_mirror_of_a_group_with_a_one_sided_outline_keeps_its_shown_box() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let b = square(&mut s, "b", 10.0, 100.0, 50.0);
    let g = group(&mut s, &[a, b]);
    let o = offset(&mut s, &[a], 3.0);
    let shown = |s: &Session| shown_box(s, &[a, b, o]);
    let before = shown(&s);
    assert!(
        before.x0 < placed_box(&s, a).x0 - 2.9,
        "the outline sticks out on the left"
    );
    for (axis, about) in [
        ("horizontal", "group"),
        ("vertical", "group"),
        ("horizontal", "each"),
    ] {
        run(
            &mut s,
            "object.mirror",
            json!({ "ids": [g], "axis": axis, "about": about }),
        );
        let after = shown(&s);
        for (x, y) in [
            (after.x0, before.x0),
            (after.y0, before.y0),
            (after.x1, before.x1),
            (after.y1, before.y1),
        ] {
            assert!((x - y).abs() < 1e-6, "{axis} {about}: {after:?} {before:?}");
        }
        let (src, out) = (placed_box(&s, a), placed_box(&s, o));
        assert!((src.center() - out.center()).hypot() < 1e-6);
    }
}

#[test]
fn auto_arrange_turns_an_outline_with_its_source() {
    let d = common::dirs();
    let mut s = common::session(&d);
    // A wall leaves a free column too narrow for the bar unless it turns.
    rect(&mut s, 80.0, 290.0, 210.0, 5.0);
    let bar = rect(&mut s, 240.0, 14.0, 10.0, 120.0);
    let o = offset(&mut s, &[bar], 3.0);
    let r = run(
        &mut s,
        "arrange.auto",
        json!({ "ids": [o], "allow_turning": true }),
    );
    assert_eq!(r["did_not_fit"], json!([]), "{r}");
    assert_eq!(r["turned"], json!([o]), "{r}");
    assert!((transform(&s, bar).rotation_deg - 90.0).abs() < 1e-9);
    let (src, out) = (placed_box(&s, bar), placed_box(&s, o));
    assert!(
        (src.center() - out.center()).hypot() < 1e-6,
        "{src:?} {out:?}"
    );
    assert!((out.width() - 20.0).abs() < 0.01, "{out:?}");
}

#[test]
fn distribute_says_why_an_outline_and_its_original_count_as_one() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 50.0, 50.0);
    let o = offset(&mut s, &[a], 3.0);
    let c = square(&mut s, "c", 10.0, 120.0, 80.0);
    let e = s
        .execute(
            "arrange.distribute",
            json!({ "ids": [a, o, c], "axis": "horizontal" }),
            Origin::User,
        )
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("An outline and its original count as one."),
        "{e}"
    );
}

#[test]
fn copies_of_an_outline_and_its_source_follow_each_other() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = offset(&mut s, &[a], 3.0);
    let g = geometry(&s, o);
    let ids = run(
        &mut s,
        "object.duplicate",
        json!({ "ids": [a, o], "offset_mm": [40, 0] }),
    )["ids"]
        .clone();
    let (a2, o2) = (ids[0].as_u64().unwrap(), ids[1].as_u64().unwrap());
    let doc = &s.doc().document;
    let copy = doc.get(ObjectId(o2)).unwrap();
    assert_eq!(
        copy.offset.as_ref().unwrap().source_ids(),
        vec![ObjectId(a2)]
    );
    assert!(
        Arc::ptr_eq(&g, &copy.geometry),
        "a rigid copy shares the geometry"
    );
    assert!((placed_box(&s, a2).center() - placed_box(&s, o2).center()).hypot() < 1e-6);
    // The copy follows its own source, and the original stays.
    let before = placed_box(&s, o);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [a2], "x_mm": 120.0, "y_mm": 80.0 }),
    );
    assert!((placed_box(&s, a2).center() - placed_box(&s, o2).center()).hypot() < 1e-6);
    assert_eq!(placed_box(&s, o), before);
}

#[test]
fn a_copy_of_the_outline_alone_is_plain_and_a_copy_of_the_source_alone_has_none() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = offset(&mut s, &[a], 3.0);
    let o2 = run(&mut s, "object.duplicate", json!({ "ids": [o] }))["ids"][0]
        .as_u64()
        .unwrap();
    assert!(s.doc().document.get(ObjectId(o2)).unwrap().offset.is_none());
    // It stays where it was put: the original's box, moved by the offset.
    let want = placed_box(&s, o) + kurbo::Vec2::new(10.0, 10.0);
    let got = placed_box(&s, o2);
    assert!((got.center() - want.center()).hypot() < 1e-6);
    assert!((got.width() - want.width()).abs() < 1e-6);
    let count = |s: &Session| {
        s.doc()
            .document
            .objects
            .iter()
            .filter(|x| x.offset.is_some())
            .count()
    };
    let before = count(&s);
    run(&mut s, "object.duplicate", json!({ "ids": [a] }));
    assert_eq!(count(&s), before);
}

#[test]
fn a_linked_pattern_gives_each_copy_its_own_outline() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = offset(&mut s, &[a], 3.0);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": o, "count": 3, "linked": true }),
    );
    let doc = &s.doc().document;
    let copies: Vec<ObjectId> = r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| ObjectId(v.as_u64().unwrap()))
        .collect();
    assert_eq!(copies.len(), 3);
    assert!(copies.iter().all(|c| doc.get(*c).unwrap().offset.is_some()));
    let outlines: Vec<&flatcraft_core::document::Object> =
        doc.objects.iter().filter(|x| x.offset.is_some()).collect();
    assert_eq!(outlines.len(), 4);
    assert!(outlines.iter().all(|x| x.link_group.is_none()));
    let group = doc
        .get(ObjectId(a))
        .unwrap()
        .link_group
        .expect("the sources are linked copies");
    let mut sources = std::collections::BTreeSet::new();
    for x in &outlines {
        let src = x.offset.as_ref().unwrap().source_ids();
        assert_eq!(src.len(), 1);
        assert_eq!(doc.get(src[0]).unwrap().link_group, Some(group));
        sources.insert(src[0]);
    }
    assert_eq!(sources.len(), 4, "each outline has its own source");
    for x in &outlines {
        let src = x.offset.as_ref().unwrap().source_ids()[0].0;
        assert!((placed_box(&s, src).center() - placed_box(&s, x.id.0).center()).hypot() < 1e-6);
    }
    // A shared change rebuilds every outline.
    let before: Vec<_> = outlines.iter().map(|x| x.geometry.clone()).collect();
    run(&mut s, "object.scale", json!({ "ids": [a], "factor": 1.2 }));
    let after: Vec<_> = s
        .doc()
        .document
        .objects
        .iter()
        .filter(|x| x.offset.is_some())
        .map(|x| x.geometry.clone())
        .collect();
    assert_eq!(after.len(), 4);
    assert!(before.iter().zip(&after).all(|(b, a)| !Arc::ptr_eq(b, a)));
    let err = s
        .execute("object.link", json!({ "ids": [o, a] }), Origin::Agent)
        .unwrap_err();
    assert!(
        err.to_string().contains("never joins linked copies"),
        "{err}"
    );
}

/// The document of `s` with every object's geometry: what undo and redo
/// must give back exactly.
fn doc_key(s: &Session) -> (serde_json::Value, Vec<Vec<CutPath>>) {
    let doc = &s.doc().document;
    (
        serde_json::to_value(doc).unwrap(),
        doc.objects.iter().map(|o| (*o.geometry).clone()).collect(),
    )
}

#[test]
fn copies_of_an_outline_undo_and_redo_in_one_step() {
    for linked in [false, true] {
        let d = common::dirs();
        let mut s = common::session(&d);
        let a = square(&mut s, "a", 20.0, 20.0, 20.0);
        let o = offset(&mut s, &[a], 3.0);
        let before = doc_key(&s);
        let undo = s.doc().undo.undo_len();
        run(
            &mut s,
            "object.copies",
            json!({ "id": o, "count": 2, "linked": linked }),
        );
        assert_eq!(s.doc().undo.undo_len(), undo + 1, "linked {linked}");
        let after = doc_key(&s);
        run(&mut s, "edit.undo", json!({}));
        assert!(doc_key(&s) == before, "undo, linked {linked}");
        run(&mut s, "edit.redo", json!({}));
        assert!(doc_key(&s) == after, "redo, linked {linked}");
    }
}

#[test]
fn a_circular_pattern_of_an_outline_brings_its_source_along() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 60.0, 60.0);
    let o = offset(&mut s, &[a], 3.0);
    let g = geometry(&s, o);
    let r = run(
        &mut s,
        "object.circular_copies",
        json!({ "ids": [o], "count": 4, "center_mm": [120.0, 120.0] }),
    );
    let doc = &s.doc().document;
    let copies: Vec<u64> = r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    assert_eq!(copies.len(), 3);
    assert_eq!(doc.objects.iter().filter(|x| x.offset.is_some()).count(), 4);
    for c in copies {
        let copy = doc.get(ObjectId(c)).unwrap();
        let src = copy.offset.as_ref().unwrap().source_ids()[0];
        assert_ne!(src, ObjectId(a));
        assert!(Arc::ptr_eq(&g, &copy.geometry), "a turned copy is carried");
        assert!((placed_box(&s, src.0).center() - placed_box(&s, c).center()).hypot() < 1e-6);
    }
}

#[test]
fn an_outline_keeps_its_cut_mode_but_takes_an_overcut() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let a = square(&mut s, "a", 20.0, 20.0, 20.0);
    let o = offset(&mut s, &[a], 3.0);
    for p in [
        json!({ "ids": [o], "mode": "all_lines" }),
        json!({ "ids": [o], "strokes": "outline", "overcut_mm": 1.0 }),
    ] {
        let err = s
            .execute("object.set_cut_options", p, Origin::Agent)
            .unwrap_err();
        assert!(err.to_string().contains("cut along its line"), "{err}");
    }
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [o], "overcut_mm": 1.0 }),
    );
    assert_eq!(
        s.doc().document.get(ObjectId(o)).unwrap().cut.overcut_mm,
        Some(1.0)
    );
}

#[test]
fn a_straight_line_with_an_outline_scales_by_a_factor() {
    let d = common::dirs();
    let mut s = common::session(&d);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="10mm" viewBox="0 0 40 10"><path d="M0 5 H40" stroke="black" fill="none"/></svg>"#;
    let a = run(
        &mut s,
        "object.import_svg",
        json!({ "name": "line", "svg": svg }),
    )["id"]
        .as_u64()
        .unwrap();
    let o = offset(&mut s, &[a], 2.0);
    let (la, lo) = (placed_box(&s, a), placed_box(&s, o));
    assert!(la.height() < 1e-9, "a straight line: {la:?}");
    run(&mut s, "object.scale", json!({ "ids": [o], "factor": 2.0 }));
    // The line has no height, so the factor alone sizes that way; the
    // outline keeps its 2 mm around the line.
    let (na, no) = (placed_box(&s, a), placed_box(&s, o));
    assert!(
        (na.width() - 2.0 * la.width()).abs() < 0.01,
        "{la:?} -> {na:?}"
    );
    assert!(
        (no.width() - (na.width() + 4.0)).abs() < 0.05,
        "{lo:?} -> {no:?}"
    );
    assert!(no.width() <= 2.0 * lo.width() + 0.01, "{lo:?} -> {no:?}");
}
