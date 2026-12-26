//! Moving single lines of an object into another step and back: the
//! projection that cuts them there, its own styles, the step a new one
//! goes into, and a lost line that falls back to being cut.

use crate::common;
use std::path::Path;
use std::time::{Duration, SystemTime};

use common::*;
use flatcraft_core::document::{Object, ObjectId, StepId, Tool};
use flatcraft_core::line_style::LineStyle;
use flatcraft_engine::commands::steps::PEN_FORCE;
use flatcraft_engine::line_styles::{LINE_RESET_KEY, cut_elsewhere, cut_nowhere, style_of_ring};
use flatcraft_engine::machine_tools::NewTool;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::shapes::view::index_now;
use serde_json::{Value, json};

/// A box net: a 80 x 40 mm body with four fold lines across it, each an
/// open line of its own (rings 1 to 4).
fn box_net(fold_x: f64) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H80V40H0Z" fill="#000"/>
<path d="M20 0V40" fill="none" stroke="#000" stroke-width="0.5"/>
<path d="M40 0V40" fill="none" stroke="#000" stroke-width="0.5"/>
<path d="M{fold_x} 0V40" fill="none" stroke="#000" stroke-width="0.5"/>
<path d="M0 20H20" fill="none" stroke="#000" stroke-width="0.5"/>
</svg>"##
    )
}

const OUTLINE: usize = 0;
const FOLDS: [usize; 4] = [1, 2, 3, 4];

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn exists(s: &Session, id: u64) -> bool {
    s.doc().document.get(ObjectId(id)).is_some()
}

/// The refs of base rings `rings` of `id`, as object.shapes numbers them.
fn refs(s: &Session, id: u64, rings: &[usize]) -> Value {
    let index = index_now(obj(s, id));
    json!(rings.iter().map(|&r| index.ref_of(r)).collect::<Vec<_>>())
}

/// A box net whose four lines are Fold, in step 1.
fn folded_net(s: &mut Session) -> u64 {
    let id = import_svg(s, "net", &box_net(60.0));
    let shapes = refs(s, id, &FOLDS);
    run(
        s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": shapes, "style": "fold" }),
    );
    id
}

fn add_step(s: &mut Session) -> u64 {
    run(s, "steps.add", json!({}))["id"].as_u64().unwrap()
}

fn move_to(s: &mut Session, id: u64, rings: &[usize], step: u64) -> Value {
    let shapes = refs(s, id, rings);
    run(
        s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": shapes, "step": step }),
    )
}

fn member(r: &Value) -> u64 {
    r["member"].as_u64().unwrap()
}

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

fn refusal(s: &mut Session, params: Value) -> String {
    match s.execute("shape.move_to_step", params, Origin::User) {
        Ok(v) => panic!("shape.move_to_step was not refused: {v}"),
        Err(CommandError::Refused(why)) => why,
        Err(e) => panic!("shape.move_to_step: not a refusal: {e:?}"),
    }
}

#[test]
fn moving_fold_lines_makes_a_projection_with_only_them() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let step = add_step(&mut s);
    let r = move_to(&mut s, id, &FOLDS, step);
    assert_eq!(r["step"], json!(step), "{r}");
    assert_eq!(r["created"], json!(true), "{r}");
    assert_eq!(r["removed"], json!([]), "{r}");
    let proj = member(&r);
    let p = obj(&s, proj);
    assert_eq!(p.step, StepId(step as u32));
    assert_eq!(p.projection.map(|p| p.source), Some(ObjectId(id)));
    assert_eq!(p.line_style, LineStyle::None);
    assert_eq!(p.line_styles.list.len(), 4);
    assert_eq!(style_of_ring(p, OUTLINE), LineStyle::None);
    for r in FOLDS {
        assert_eq!(style_of_ring(p, r), LineStyle::fold(), "ring {r} there");
        assert_eq!(
            style_of_ring(obj(&s, id), r),
            LineStyle::None,
            "ring {r} here"
        );
    }
    assert_eq!(style_of_ring(obj(&s, id), OUTLINE), LineStyle::Cut);
    assert_eq!(obj(&s, id).step, StepId(1));
    assert!(cut_nowhere(&s.doc().document, ObjectId(id)).is_empty());
}

#[test]
fn moving_into_a_step_with_a_member_reuses_it() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let step = add_step(&mut s);
    let proj = run(
        &mut s,
        "object.project",
        json!({ "ids": [id], "step": step }),
    )["projections"][0]
        .as_u64()
        .unwrap();
    // Two lines dashed here: they take that style along.
    let shapes = refs(&s, id, &FOLDS[..2]);
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": shapes, "style": "dashed" }),
    );
    let r = move_to(&mut s, id, &FOLDS[..2], step);
    assert_eq!(member(&r), proj, "{r}");
    assert_eq!(r["created"], json!(false), "{r}");
    let p = obj(&s, proj);
    assert_eq!(p.line_style, LineStyle::Cut, "its own style stays");
    assert_eq!(style_of_ring(p, FOLDS[0]), LineStyle::dashed());
    assert_eq!(style_of_ring(p, FOLDS[1]), LineStyle::dashed());
    assert_eq!(style_of_ring(p, FOLDS[2]), LineStyle::fold());
    assert_eq!(style_of_ring(p, OUTLINE), LineStyle::Cut);
    let o = obj(&s, id);
    assert_eq!(style_of_ring(o, FOLDS[0]), LineStyle::None);
    assert_eq!(style_of_ring(o, FOLDS[1]), LineStyle::None);
    assert_eq!(style_of_ring(o, FOLDS[2]), LineStyle::fold());
    let projections = s
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.projection.is_some())
        .count();
    assert_eq!(projections, 1, "no second projection");
}

#[test]
fn moving_back_turns_them_on_and_removes_the_empty_projection() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let step = add_step(&mut s);
    let proj = member(&move_to(&mut s, id, &FOLDS, step));
    // Their style in step 2 is tear off now.
    let shapes = refs(&s, proj, &FOLDS);
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": proj, "shapes": shapes, "style": "tear_off" }),
    );
    let before = undo_len(&s);
    let r = move_to(&mut s, proj, &FOLDS, 1);
    assert_eq!(member(&r), id, "{r}");
    assert_eq!(r["created"], json!(false), "{r}");
    assert_eq!(r["removed"], json!([proj]), "{r}");
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    assert!(!exists(&s, proj), "the empty projection is gone");
    for r in FOLDS {
        assert_eq!(style_of_ring(obj(&s, id), r), LineStyle::tear_off());
    }
    assert!(s.doc().selection.iter().all(|i| i.0 != proj));

    run(&mut s, "edit.undo", json!({}));
    assert!(exists(&s, proj), "undo brings the projection back");
    for r in FOLDS {
        assert_eq!(style_of_ring(obj(&s, proj), r), LineStyle::tear_off());
        assert_eq!(style_of_ring(obj(&s, id), r), LineStyle::None);
    }
}

#[test]
fn new_step_copies_the_current_steps_settings_and_tool() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let other = add_step(&mut s);
    run(&mut s, "steps.set", json!({ "id": 1, "force": 20 }));
    let shapes = refs(&s, id, &FOLDS[..1]);
    let r = run(
        &mut s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": shapes, "new_step": true }),
    );
    let new = r["step"].as_u64().unwrap() as u32;
    let job = &s.doc().document.job;
    let (first, step) = (job.step(StepId(1)).unwrap(), job.step(StepId(new)).unwrap());
    assert_eq!(step.material_id, first.material_id);
    assert_eq!(step.force, Some(20));
    assert_eq!(step.tool, Tool::Blade);
    let order: Vec<u32> = job.steps.iter().map(|s| s.id.0).collect();
    assert_eq!(
        order,
        [1, new, other as u32],
        "right after the object's step"
    );
    assert_eq!(s.doc().document.active_step(), StepId(1), "not made active");
    assert_eq!(obj(&s, member(&r)).step, StepId(new));

    // From a pen step: a pen step with the pen's force, not a typed one.
    let pen = json!({ "id": 1, "tool": "pen", "force": 20 });
    run(&mut s, "steps.set", pen);
    assert_eq!(
        s.doc().document.job.step(StepId(1)).unwrap().force,
        Some(20)
    );
    let shapes = refs(&s, id, &FOLDS[1..2]);
    let r = run(
        &mut s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": shapes, "new_step": true }),
    );
    let pen = r["step"].as_u64().unwrap() as u32;
    let step = s.doc().document.job.step(StepId(pen)).unwrap();
    assert_eq!(step.tool, Tool::Pen);
    assert_eq!(step.force, Some(PEN_FORCE));
}

#[test]
fn refusals_have_clear_messages() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let other = import_svg(&mut s, "o", LETTER_O);
    let step = add_step(&mut s);
    let group = run(&mut s, "object.group", json!({ "ids": [id, other] }))["group_id"]
        .as_u64()
        .unwrap();
    let before = (undo_len(&s), s.doc().document.job.steps.len());

    let shapes = refs(&s, id, &FOLDS);
    assert_eq!(
        refusal(
            &mut s,
            json!({ "id": group, "shapes": shapes, "step": step })
        ),
        "Lines move one object at a time. Go inside one object and pick its lines."
    );
    assert_eq!(
        refusal(&mut s, json!({ "id": id, "shapes": [], "step": step })),
        "Pick lines inside the object first."
    );
    assert_eq!(
        refusal(&mut s, json!({ "id": id, "shapes": shapes, "step": 1 })),
        "These lines are in this step already. Pick another step."
    );
    // Lines that are None here (and a None one among others is passed by).
    let first = refs(&s, id, &FOLDS[..1]);
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": first, "style": "none" }),
    );
    let before = (undo_len(&s), before.1);
    for params in [
        json!({ "id": id, "shapes": first, "step": step }),
        json!({ "id": id, "shapes": first, "new_step": true }),
    ] {
        assert_eq!(
            refusal(&mut s, params),
            "These lines are not cut in this step, so there is nothing to move."
        );
    }
    assert_eq!(
        (undo_len(&s), s.doc().document.job.steps.len()),
        before,
        "a refused move adds no step and no undo step"
    );
    // A hidden line is no line either.
    let outline = refs(&s, id, &[FOLDS[3]]);
    run(&mut s, "shape.hide", json!({ "id": id, "shapes": outline }));
    let both = refs(&s, id, &[FOLDS[0], FOLDS[3]]);
    assert_eq!(
        refusal(&mut s, json!({ "id": id, "shapes": both, "step": step })),
        "These lines are not cut in this step, so there is nothing to move."
    );
    let r = move_to(&mut s, id, &FOLDS[..2], step);
    let p = obj(&s, member(&r));
    assert_eq!(style_of_ring(p, FOLDS[0]), LineStyle::None, "passed by");
    assert_eq!(style_of_ring(p, FOLDS[1]), LineStyle::fold());

    // At 9 steps there is no room for a new one.
    while s.doc().document.job.steps.len() < 9 {
        add_step(&mut s);
    }
    let shapes = refs(&s, id, &FOLDS[2..3]);
    assert_eq!(
        refusal(
            &mut s,
            json!({ "id": id, "shapes": shapes, "new_step": true })
        ),
        "A project has at most 9 steps."
    );
    // step and new_step: one of them.
    for params in [
        json!({ "id": id, "shapes": shapes }),
        json!({ "id": id, "shapes": shapes, "step": step, "new_step": true }),
    ] {
        assert!(matches!(
            s.execute("shape.move_to_step", params, Origin::User),
            Err(CommandError::InvalidParams(_))
        ));
    }
}

#[test]
fn undo_restores_both_steps() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let steps = s.doc().document.job.steps.len();
    let objects = s.doc().document.objects.len();
    let before = undo_len(&s);
    let shapes = refs(&s, id, &FOLDS);
    run(
        &mut s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": shapes, "new_step": true }),
    );
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.steps.len(), steps, "the new step goes");
    assert_eq!(
        s.doc().document.objects.len(),
        objects,
        "the projection goes"
    );
    for r in FOLDS {
        assert_eq!(style_of_ring(obj(&s, id), r), LineStyle::fold());
    }
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc().document.job.steps.len(), steps + 1);
    for r in FOLDS {
        assert_eq!(style_of_ring(obj(&s, id), r), LineStyle::None);
    }
}

fn change(path: &Path, text: &str) {
    std::fs::write(path, text).unwrap();
    let f = std::fs::File::options().write(true).open(path).unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(60))
        .unwrap();
}

#[test]
fn a_lost_exception_falls_back_to_cut_in_the_original() {
    let d = dirs();
    let mut s = session(&d);
    let path = d.out.path().join("net.svg");
    change(&path, &box_net(60.0));
    let id = run(&mut s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let step = add_step(&mut s);
    let proj = member(&move_to(&mut s, id, &[FOLDS[2]], step));
    assert_eq!(style_of_ring(obj(&s, id), FOLDS[2]), LineStyle::None);

    // The line moves 10 mm in the file: too far to be found again.
    change(&path, &box_net(70.0));
    let r = run(&mut s, "object.reload", json!({ "ids": [id] }));
    let reset = r[LINE_RESET_KEY].as_array().cloned().unwrap_or_default();
    assert!(
        reset.iter().any(|e| e["id"] == json!(id)),
        "the original is listed: {r}"
    );
    // The rings keep the file's order: the moved line is still ring 3.
    assert_eq!(index_now(obj(&s, id)).rings.len(), 5);
    assert_eq!(style_of_ring(obj(&s, id), FOLDS[2]), LineStyle::Cut);
    assert!(obj(&s, id).line_styles.is_empty());
    assert!(cut_nowhere(&s.doc().document, ObjectId(id)).is_empty());
    assert!(exists(&s, proj));
}

#[test]
fn cut_elsewhere_names_the_step() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let step = add_step(&mut s);
    move_to(&mut s, id, &FOLDS[1..3], step);
    let step = StepId(step as u32);
    assert_eq!(
        cut_elsewhere(&s.doc().document, ObjectId(id)),
        [(FOLDS[1], step), (FOLDS[2], step)]
    );
}

#[test]
fn a_member_of_a_projected_group_stays_when_it_cuts_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let other = import_svg(&mut s, "o", LETTER_O);
    let step = add_step(&mut s);
    let group = run(&mut s, "object.group", json!({ "ids": [id, other] }))["group_id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.project",
        json!({ "ids": [group], "step": step }),
    );
    let proj = s
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.projection.is_some_and(|p| p.source == ObjectId(id)))
        .unwrap()
        .id
        .0;
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [proj], "style": "none" }),
    );
    let shapes = refs(&s, proj, &FOLDS);
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": proj, "shapes": shapes, "style": "fold" }),
    );
    let r = move_to(&mut s, proj, &FOLDS, 1);
    // Its projected group would only make it again.
    assert_eq!(r["removed"], json!([]), "{r}");
    assert!(exists(&s, proj));
    let members = s
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.projection.is_some_and(|p| p.source == ObjectId(id)))
        .count();
    assert_eq!(members, 1);
    assert!(cut_nowhere(&s.doc().document, ObjectId(id)).is_empty());
}

/// The member of the family of `id` in `step`.
fn member_in(s: &Session, id: u64, step: u64) -> Option<u64> {
    flatcraft_engine::line_styles::family(&s.doc().document, ObjectId(id))
        .into_iter()
        .find(|m| obj(s, m.0).step == StepId(step as u32))
        .map(|m| m.0)
}

#[test]
fn moving_lines_of_a_linked_copy_moves_them_for_every_copy() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let copy = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let step = add_step(&mut s);
    let objects = s.doc().document.objects.len();
    let before = undo_len(&s);
    let r = move_to(&mut s, id, &FOLDS[..1], step);
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    let (p_id, p_copy) = (
        member_in(&s, id, step).unwrap(),
        member_in(&s, copy, step).unwrap(),
    );
    assert_eq!(member(&r), p_id, "{r}");
    assert_eq!(r["members"], json!([p_id, p_copy]), "{r}");
    for (o, p) in [(id, p_id), (copy, p_copy)] {
        assert_eq!(obj(&s, p).projection.map(|x| x.source), Some(ObjectId(o)));
        assert_eq!(style_of_ring(obj(&s, p), FOLDS[0]), LineStyle::fold());
        assert_eq!(style_of_ring(obj(&s, p), FOLDS[1]), LineStyle::None);
        assert_eq!(style_of_ring(obj(&s, o), FOLDS[0]), LineStyle::None);
        assert!(cut_nowhere(&s.doc().document, ObjectId(o)).is_empty());
    }

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.objects.len(), objects, "undo restores all");
    for o in [id, copy] {
        assert_eq!(style_of_ring(obj(&s, o), FOLDS[0]), LineStyle::fold());
    }
    run(&mut s, "edit.redo", json!({}));

    // Back from one projection: both go.
    let r = move_to(&mut s, p_copy, &FOLDS[..1], 1);
    assert_eq!(member(&r), copy, "{r}");
    assert_eq!(r["members"], json!([id, copy]), "{r}");
    assert_eq!(r["removed"], json!([p_id, p_copy]), "{r}");
    assert!(!exists(&s, p_id) && !exists(&s, p_copy));
    for o in [id, copy] {
        assert_eq!(style_of_ring(obj(&s, o), FOLDS[0]), LineStyle::fold());
    }
}

/// A folded net with one linked copy; the copy.
fn linked_pair(s: &mut Session, id: u64) -> u64 {
    run(
        s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    )["ids"][0]
        .as_u64()
        .unwrap()
}

/// What a refused move must leave as it was.
fn snapshot(s: &Session) -> (usize, usize, String) {
    let doc = &s.doc().document;
    (
        undo_len(s),
        doc.job.steps.len(),
        format!("{:?}", doc.objects),
    )
}

#[test]
fn linked_copies_in_other_steps_are_refused() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let copy = linked_pair(&mut s, id);
    let step = add_step(&mut s);
    let three = add_step(&mut s);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [copy], "step": three }),
    );
    let before = snapshot(&s);
    let shapes = refs(&s, id, &FOLDS[..1]);
    for params in [
        json!({ "id": id, "shapes": shapes, "step": step }),
        json!({ "id": id, "shapes": shapes, "new_step": true }),
        json!({ "id": copy, "shapes": shapes, "step": step }),
    ] {
        assert_eq!(
            refusal(&mut s, params),
            "Linked copies of this object sit in other steps. Move lines works when they are all in one step."
        );
    }
    assert_eq!(snapshot(&s), before, "nothing changed");
}

#[test]
fn a_copy_that_cannot_take_the_lines_refuses_the_move() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let copy = linked_pair(&mut s, id);
    let step = add_step(&mut s);
    let stale = run(
        &mut s,
        "object.project",
        json!({ "ids": [copy], "step": step }),
    )["projections"][0]
        .as_u64()
        .unwrap();
    // Its base is no longer its original's geometry: no line is known there.
    let o = s.doc_mut().document.get_mut(ObjectId(stale)).unwrap();
    o.geometry = std::sync::Arc::new((*o.geometry).clone());
    let before = snapshot(&s);
    let shapes = refs(&s, id, &FOLDS[..1]);
    assert_eq!(
        refusal(&mut s, json!({ "id": id, "shapes": shapes, "step": step })),
        "These lines could not be placed in that step for every linked copy, so nothing was moved."
    );
    assert_eq!(snapshot(&s), before, "nothing changed");

    // The engine leaves the document as it was too.
    let mut doc = s.doc().document.clone();
    let err = flatcraft_engine::line_styles::move_to_step(
        &mut doc,
        ObjectId(id),
        &FOLDS[..1],
        StepId(step as u32),
    );
    assert!(err.is_err());
    assert_eq!(
        format!("{:?}", doc.objects),
        format!("{:?}", s.doc().document.objects)
    );
}

// ---------------------------------------------------------------- new linked copies

/// A folded net whose first fold line is moved to a new step; the step.
fn moved_net(s: &mut Session) -> (u64, u64) {
    let id = folded_net(s);
    let step = add_step(s);
    move_to(s, id, &FOLDS[..1], step);
    (id, step)
}

/// `copy` has its own member in `step` that cuts the moved fold line, and
/// no line of it is cut nowhere.
fn projected_like_its_sibling(s: &Session, copy: u64, step: u64) {
    let p = member_in(s, copy, step).expect("a member in the step");
    assert_ne!(p, copy);
    let o = obj(s, p);
    assert_eq!(o.projection.map(|x| x.source), Some(ObjectId(copy)));
    assert_eq!(o.line_style, LineStyle::None);
    assert_eq!(style_of_ring(o, FOLDS[0]), LineStyle::fold());
    assert_eq!(style_of_ring(o, FOLDS[1]), LineStyle::None);
    assert_eq!(style_of_ring(obj(s, copy), FOLDS[0]), LineStyle::None);
    assert!(cut_nowhere(&s.doc().document, ObjectId(copy)).is_empty());
}

#[test]
fn a_linked_copy_made_after_a_move_gets_its_member() {
    let d = dirs();
    let mut s = session(&d);
    let (id, step) = moved_net(&mut s);
    let copy = linked_pair(&mut s, id);
    projected_like_its_sibling(&s, copy, step);
    // The original keeps its one member.
    assert!(cut_nowhere(&s.doc().document, ObjectId(id)).is_empty());
}

#[test]
fn a_duplicate_of_a_linked_copy_gets_its_member_and_undo_takes_both() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let copy = linked_pair(&mut s, id);
    let step = add_step(&mut s);
    move_to(&mut s, id, &FOLDS[..1], step);
    let objects = s.doc().document.objects.len();
    let before = undo_len(&s);
    let r = run(&mut s, "object.duplicate", json!({ "ids": [copy] }));
    let dup = r["ids"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    assert_eq!(obj(&s, dup).link_group, obj(&s, id).link_group, "linked");
    projected_like_its_sibling(&s, dup, step);
    assert_eq!(s.doc().document.objects.len(), objects + 2);
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.objects.len(), objects);
    assert!(!exists(&s, dup));
}

/// A linked copy pasted into its document joins its set again: it gets
/// its member too.
#[test]
fn a_pasted_linked_copy_gets_its_member() {
    let d = dirs();
    let mut s = session(&d);
    let id = folded_net(&mut s);
    let copy = linked_pair(&mut s, id);
    let step = add_step(&mut s);
    move_to(&mut s, id, &FOLDS[..1], step);
    run(&mut s, "object.copy", json!({ "ids": [copy] }));
    let r = run(&mut s, "object.paste", json!({}));
    let new = r["objects"][0].as_u64().unwrap_or_else(|| panic!("{r}"));
    assert_eq!(obj(&s, new).link_group, obj(&s, id).link_group, "{r}");
    projected_like_its_sibling(&s, new, step);
}

#[test]
fn a_member_deleted_by_hand_is_not_made_again() {
    let d = dirs();
    let mut s = session(&d);
    let (id, step) = moved_net(&mut s);
    let copy = linked_pair(&mut s, id);
    let p = member_in(&s, copy, step).unwrap();
    run(&mut s, "object.delete", json!({ "ids": [p] }));
    let name = obj(&s, copy).name.clone();
    run(
        &mut s,
        "object.rename",
        json!({ "id": copy, "name": format!("{name} again") }),
    );
    assert_eq!(member_in(&s, copy, step), None, "not made again");
    assert_eq!(
        cut_nowhere(&s.doc().document, ObjectId(copy)),
        [FOLDS[0]],
        "it is cut nowhere now, which the check reports"
    );
}

#[test]
fn auto_copies_get_members_and_a_rebuild_does_not_pile_them_up() {
    let d = dirs();
    let mut s = session(&d);
    let (id, step) = moved_net(&mut s);
    let r = run(
        &mut s,
        "group.auto_copy",
        json!({ "id": id, "frame": { "x": 0.0, "y": 0.0, "w": 280.0, "h": 280.0 }, "count": 3 }),
    );
    let g = r["group_id"].as_u64().unwrap();
    let copies: Vec<u64> = r["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .filter(|&m| m != id)
        .collect();
    assert_eq!(copies.len(), 2, "{r}");
    for &c in &copies {
        projected_like_its_sibling(&s, c, step);
    }
    let in_step = |s: &Session| {
        s.doc()
            .document
            .objects
            .iter()
            .filter(|o| o.step == StepId(step as u32))
            .count()
    };
    assert_eq!(in_step(&s), 3);
    run(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": g, "count": 4 }),
    );
    assert_eq!(in_step(&s), 4, "one more copy, one more member");
    run(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": g, "count": 2 }),
    );
    run(
        &mut s,
        "group.set_auto_copy",
        json!({ "group_id": g, "count": 3 }),
    );
    let doc = &s.doc().document;
    let originals: Vec<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| o.step == StepId(1) && o.projection.is_none())
        .map(|o| o.id)
        .collect();
    for o in &originals {
        assert!(cut_nowhere(doc, *o).is_empty(), "{o:?}");
    }
    assert_eq!(in_step(&s), originals.len(), "one member per copy, no pile");
}

/// A member that cuts only moved lines goes when its original is deleted,
/// in the same undo step, instead of staying as a plain object that cuts
/// the lines of an object that is gone.
#[test]
fn deleting_the_original_takes_its_member_along() {
    let d = dirs();
    let mut s = session(&d);
    let (id, step) = moved_net(&mut s);
    let p = member_in(&s, id, step).unwrap();
    let objects = s.doc().document.objects.len();
    run(&mut s, "object.delete", json!({ "ids": [id] }));
    assert!(!exists(&s, id) && !exists(&s, p));
    assert_eq!(s.doc().document.objects.len(), objects - 2);
    run(&mut s, "edit.undo", json!({}));
    assert!(exists(&s, id) && exists(&s, p));
    assert_eq!(obj(&s, p).projection.map(|x| x.source), Some(ObjectId(id)));
}

/// The one line `ring` of a folded net moved into a step of its own.
fn move_to_new_step(s: &mut Session, id: u64) -> u32 {
    let shapes = refs(s, id, &FOLDS[..1]);
    let r = run(
        s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": shapes, "new_step": true }),
    );
    r["step"].as_u64().unwrap() as u32
}

/// A folded net on File Output with the pen "Gel" (speed 3, force 7) as the
/// last one used, and step 1 a pen step.
fn drawn_net(s: &mut Session) -> (u64, String) {
    let id = folded_net(s);
    let gpgl = "file-output-gpgl-cameo2";
    let m = s.machines.for_profile(gpgl).unwrap().id.clone();
    run(s, "job.set_plotter", json!({ "id": gpgl }));
    run(s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let pen = NewTool::Pen {
        name: "Gel".into(),
        speed: 3,
        force: 7,
    };
    let gel = s.add_tool(&m, pen, None).unwrap();
    s.put_tool_in(&m, &gel).unwrap();
    (id, gel)
}

#[test]
fn a_new_step_from_an_unnamed_pen_takes_the_last_pen() {
    let d = dirs();
    let mut s = session(&d);
    let (id, gel) = drawn_net(&mut s);
    let new = move_to_new_step(&mut s, id);
    let step = s.doc().document.job.step(StepId(new)).unwrap();
    assert_eq!(step.tool_id.as_deref(), Some(&*gel));
    assert_eq!((step.speed, step.force), (Some(3), Some(7)));
}

#[test]
fn a_new_step_from_a_picked_pen_keeps_its_speed_and_force() {
    let d = dirs();
    let mut s = session(&d);
    let (id, gel) = drawn_net(&mut s);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": gel, "speed": 2, "force": 15 }),
    );
    let new = move_to_new_step(&mut s, id);
    let step = s.doc().document.job.step(StepId(new)).unwrap();
    assert_eq!(step.tool_id.as_deref(), Some(&*gel));
    assert_eq!((step.speed, step.force), (Some(2), Some(15)));
}

/// The new step draws with the same pen and nothing else of a blade.
#[test]
fn a_new_step_from_a_picked_pen_takes_no_blade_values() {
    let d = dirs();
    let mut s = session(&d);
    let (id, gel) = drawn_net(&mut s);
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": gel }));
    let from = &mut s.doc_mut().document.job.steps[0];
    (from.passes, from.blade_setting) = (Some(2), Some(3));
    from.values_for = Some("silhouette-ratchet".into());
    let new = move_to_new_step(&mut s, id);
    let step = s.doc().document.job.step(StepId(new)).unwrap();
    assert_eq!(
        (step.passes, step.blade_setting, &step.values_for),
        (None, None, &None)
    );
}
