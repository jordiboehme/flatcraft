//! Steps: the steps.* commands, object.set_step and the rule that every
//! object belongs to one step.

use crate::common;

use common::{dirs, import_svg, run, session, text_session};
use flatcraft_core::document::{ObjectId, StepId, Tool, ToolLike};
use flatcraft_engine::machine_tools::{NewTool, ToolChange};
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::{Value, json};

const GROUPED: &str =
    "Objects of different steps cannot be grouped. Move them into one step first.";
const OUTLINE: &str =
    "The outline and its shapes must be in the same step. Project the shapes into this step first.";

const RECT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="20" height="20"/></svg>"#;

/// A filled `w` x `h` square named `name` with its top-left at `x`, `y`.
fn rect(s: &mut Session, name: &str, x: f64, y: f64, w: f64, h: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M 0 0 H {w} V {h} H 0 Z"/></svg>"#,
    );
    let id = run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

/// Adds a step after the active one and returns its id.
fn add_step(s: &mut Session) -> u64 {
    run(s, "steps.add", json!({}))["id"].as_u64().unwrap()
}

fn make_active(s: &mut Session, id: u64) {
    run(s, "steps.show", json!({ "id": id, "active": true }));
}

fn step_of(s: &Session, id: u64) -> u32 {
    s.doc().document.get(ObjectId(id)).unwrap().step.0
}

/// The step ids in cut order.
fn order(s: &mut Session) -> Vec<u64> {
    run(s, "steps.list", json!({}))["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_u64().unwrap())
        .collect()
}

fn row(s: &mut Session, id: u64) -> Value {
    run(s, "steps.list", json!({}))["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .cloned()
        .unwrap()
}

/// The refusal text of `id`; panics when it runs or fails otherwise.
fn refused(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params, Origin::User) {
        Ok(v) => panic!("{id} was not refused: {v}"),
        Err(CommandError::Refused(why)) => why,
        Err(e) => panic!("{id}: not a refusal: {e:?}"),
    }
}

/// The text of any error of `id`; panics when it runs.
fn error(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params, Origin::User) {
        Ok(v) => panic!("{id} was not refused: {v}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn add_puts_the_step_after_the_active_one() {
    let d = dirs();
    let mut s = session(&d);
    let undo = s.doc().undo.undo_len();
    let r = run(&mut s, "steps.add", json!({}));
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(r["id"], 2, "{r}");
    assert_eq!(r["name"], "Step 2", "{r}");
    assert_eq!(r["colour"], 1, "{r}");
    assert_eq!(r["tool"], "blade", "{r}");
    assert_eq!(r["pause_before"], true, "{r}");
    assert_eq!(r["mat_stays_loaded"], true, "{r}");
    assert_eq!(r["objects"], 0, "{r}");
    assert_eq!(r["active"], false, "{r}");
    assert_eq!(r["hidden"], false, "{r}");
    for key in [
        "material_id",
        "speed",
        "force",
        "passes",
        "blade_setting",
        "note",
    ] {
        assert!(r.get(key).is_some(), "{key} in {r}");
    }
    // Step 1 is still active: the next one goes right after it.
    let three = add_step(&mut s);
    assert_eq!(order(&mut s), vec![1, three, 2]);
    make_active(&mut s, three);
    let four = add_step(&mut s);
    assert_eq!(order(&mut s), vec![1, three, four, 2]);
    // after names the step to follow.
    let five = run(
        &mut s,
        "steps.add",
        json!({ "after": 2, "name": "Border", "tool": "pen" }),
    );
    assert_eq!(five["name"], "Border");
    assert_eq!(five["tool"], "pen");
    assert_eq!(
        order(&mut s),
        vec![1, three, four, 2, five["id"].as_u64().unwrap()]
    );
    assert!(error(&mut s, "steps.add", json!({ "after": 42 })).contains("Step 42 does not exist."));
}

#[test]
fn a_tenth_step_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    for _ in 0..8 {
        add_step(&mut s);
    }
    assert_eq!(order(&mut s).len(), 9);
    let undo = s.doc().undo.undo_len();
    assert_eq!(
        refused(&mut s, "steps.add", json!({})),
        "A project has at most 9 steps."
    );
    assert_eq!(s.doc().undo.undo_len(), undo);
}

#[test]
fn new_objects_go_into_the_active_step() {
    let d = dirs();
    let mut s = text_session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    let two = add_step(&mut s);
    make_active(&mut s, two);
    let mut made = Vec::new();
    // An imported file.
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/letter_l.svg");
    let imported = run(&mut s, "object.import", json!({ "path": fixture }))["id"]
        .as_u64()
        .unwrap();
    made.push(("import", imported));
    made.push(("import_svg", rect(&mut s, "b", 60.0, 10.0, 20.0, 20.0)));
    // A paste of an object of step 1.
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    let pasted = run(&mut s, "object.paste", json!({}))["objects"][0]
        .as_u64()
        .unwrap();
    made.push(("paste", pasted));
    let data = run(
        &mut s,
        "object.paste_data",
        json!({ "kind": "text", "data": "Hi" }),
    )["id"]
        .as_u64()
        .unwrap();
    made.push(("paste_data", data));
    let text = run(
        &mut s,
        "object.text",
        json!({ "text": "AB", "at": { "x": 20.0, "y": 120.0 }, "size_mm": 10.0 }),
    )["id"]
        .as_u64()
        .unwrap();
    made.push(("text", text));
    let bridge = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[5.0, 20.0], [35.0, 20.0]] }),
    );
    // The bridge crosses a of step 1, which it does not hold.
    assert!(
        !bridge["hosts"].as_array().unwrap().contains(&json!(a)),
        "{bridge}"
    );
    made.push(("bridge", bridge["id"].as_u64().unwrap()));
    let pattern = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    )["id"]
        .as_u64()
        .unwrap();
    made.push(("test pattern", pattern));
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [imported], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    made.push(("offset", outline));
    for (what, id) in made {
        assert_eq!(step_of(&s, id), 2, "{what}");
    }
    assert_eq!(step_of(&s, a), 1);
}

#[test]
fn duplicate_stays_in_its_step() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    let two_parts = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="20mm" viewBox="0 0 50 20"><path d="M0 0H20V20H0Z"/><path d="M30 0H50V20H30Z"/></svg>"#;
    let parts = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": two_parts, "name": "two" }),
    )["id"]
        .as_u64()
        .unwrap();
    let two = add_step(&mut s);
    make_active(&mut s, two);
    let copy = run(&mut s, "object.duplicate", json!({ "ids": [a] }))["ids"][0]
        .as_u64()
        .unwrap();
    assert_eq!(step_of(&s, copy), 1, "duplicate");
    let linked = run(&mut s, "object.copies", json!({ "id": a, "count": 2 }));
    let linked = linked["ids"].as_array().unwrap();
    assert!(!linked.is_empty());
    for id in linked {
        assert_eq!(step_of(&s, id.as_u64().unwrap()), 1, "linked copy");
    }
    let r = run(&mut s, "object.break_apart", json!({ "ids": [parts] }));
    let doc = &s.doc().document;
    let broken: Vec<_> = doc
        .objects
        .iter()
        .filter(|o| o.name.starts_with("two "))
        .collect();
    assert_eq!(broken.len(), 2, "{r}");
    assert!(broken.iter().all(|o| o.step == StepId(1)), "break apart");
}

#[test]
fn grouping_two_steps_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 30.0, 10.0, 10.0, 10.0);
    let c = rect(&mut s, "c", 50.0, 10.0, 10.0, 10.0);
    let two = add_step(&mut s);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [b], "step": two }),
    );
    let undo = s.doc().undo.undo_len();
    assert_eq!(
        refused(&mut s, "object.group", json!({ "ids": [a, b] })),
        GROUPED
    );
    assert_eq!(s.doc().undo.undo_len(), undo);
    assert!(s.doc().document.groups.is_empty());
    // Nor can an object of another step go into a group.
    let g = run(&mut s, "object.group", json!({ "ids": [a, c] }))["group_id"]
        .as_u64()
        .unwrap();
    assert_eq!(
        refused(
            &mut s,
            "object.move_to_group",
            json!({ "ids": [b], "group_id": g })
        ),
        GROUPED
    );
    // One member alone cannot leave its group's step.
    assert_eq!(
        refused(
            &mut s,
            "object.set_step",
            json!({ "ids": [a], "step": two })
        ),
        GROUPED
    );
}

#[test]
fn a_broken_document_still_refuses_a_new_break() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 30.0, 10.0, 10.0, 10.0);
    let c = rect(&mut s, "c", 50.0, 10.0, 10.0, 10.0);
    let e = rect(&mut s, "e", 70.0, 10.0, 10.0, 10.0);
    let two = add_step(&mut s);
    run(&mut s, "object.group", json!({ "ids": [a, b] }));
    run(&mut s, "object.group", json!({ "ids": [c, e] }));
    // A hand-edited file: one group holds objects of two steps.
    s.doc_mut().document.get_mut(ObjectId(b)).unwrap().step = StepId(two as u32);
    // That break stays, so other changes still work...
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 1.0 }));
    // ...but a second group of two steps is refused.
    assert_eq!(
        refused(
            &mut s,
            "object.set_step",
            json!({ "ids": [c], "step": two })
        ),
        GROUPED
    );
    assert_eq!(step_of(&s, c), 1);
}

#[test]
fn a_refused_step_change_keeps_the_selection() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 30.0, 10.0, 10.0, 10.0);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.copy", json!({ "ids": [a] }));
    let two = add_step(&mut s);
    make_active(&mut s, two);
    run(&mut s, "object.select", json!({ "ids": [b] }));
    // The paste lands in step 2, inside a group of step 1.
    assert_eq!(
        refused(&mut s, "object.paste", json!({ "group_id": g })),
        GROUPED
    );
    assert_eq!(
        s.doc().selection.iter().map(|i| i.0).collect::<Vec<_>>(),
        vec![b],
        "the selection is as it was"
    );
}

#[test]
fn offset_across_steps_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    let two = add_step(&mut s);
    make_active(&mut s, two);
    let n = s.doc().document.objects.len();
    assert_eq!(
        refused(
            &mut s,
            "object.offset",
            json!({ "ids": [a], "distance_mm": 2.0 })
        ),
        OUTLINE
    );
    assert_eq!(s.doc().document.objects.len(), n);
    // In its own step it works, and the outline moves with its shape.
    make_active(&mut s, 1);
    let outline = run(
        &mut s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 2.0 }),
    )["created"][0]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [a], "step": two }),
    );
    assert_eq!(step_of(&s, outline), 2);
}

#[test]
fn set_step_on_a_group_moves_all_members() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 30.0, 10.0, 10.0, 10.0);
    let g = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    let two = add_step(&mut s);
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "object.set_step",
        json!({ "ids": [g], "step": two }),
    );
    assert_eq!(r["step"], two, "{r}");
    assert_eq!((step_of(&s, a), step_of(&s, b)), (2, 2));
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(row(&mut s, two)["objects"], 2);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!((step_of(&s, a), step_of(&s, b)), (1, 1));
    assert_eq!(
        error(&mut s, "object.set_step", json!({ "ids": [g], "step": 7 })),
        "Refused: Step 7 does not exist."
    );
}

#[test]
fn remove_with_move_puts_objects_in_the_step_before() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 30.0, 10.0, 10.0, 10.0);
    let two = add_step(&mut s);
    make_active(&mut s, two);
    let three = add_step(&mut s);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [b], "step": three }),
    );
    make_active(&mut s, three);
    // The active step goes: the step before becomes active.
    run(
        &mut s,
        "steps.remove",
        json!({ "id": three, "objects": "move" }),
    );
    assert_eq!(order(&mut s), vec![1, two]);
    assert_eq!(step_of(&s, b), 2);
    assert_eq!(s.doc().document.active_step(), StepId(2));
    // The first step's objects go into the step after it.
    run(
        &mut s,
        "steps.remove",
        json!({ "id": 1, "objects": "move" }),
    );
    assert_eq!(order(&mut s), vec![two]);
    assert_eq!((step_of(&s, a), step_of(&s, b)), (2, 2));
    assert_eq!(s.doc().document.objects.len(), 2);
}

#[test]
fn remove_with_delete_deletes_them_and_undo_restores() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 30.0, 10.0, 10.0, 10.0);
    let two = add_step(&mut s);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [b], "step": two }),
    );
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "steps.remove",
        json!({ "id": two, "objects": "delete" }),
    );
    assert_eq!(r["deleted"], json!([b]), "{r}");
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(order(&mut s), vec![1]);
    assert!(s.doc().document.get(ObjectId(b)).is_none());
    assert!(s.doc().document.get(ObjectId(a)).is_some());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), vec![1, two]);
    assert_eq!(step_of(&s, b), 2);
}

#[test]
fn the_last_step_cannot_be_removed() {
    let d = dirs();
    let mut s = session(&d);
    rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    assert_eq!(
        refused(
            &mut s,
            "steps.remove",
            json!({ "id": 1, "objects": "delete" })
        ),
        "The last step cannot be removed."
    );
    assert_eq!(s.doc().document.objects.len(), 1);
    assert_eq!(
        error(&mut s, "steps.remove", json!({ "id": 5 })),
        "Refused: Step 5 does not exist."
    );
}

#[test]
fn show_is_not_undone_and_does_not_dirty() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let two = add_step(&mut s);
    run(&mut s, "object.move", json!({ "ids": [a], "dx_mm": 5.0 }));
    let path = d.out.path().join("steps.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    assert!(!s.doc().dirty);
    let undo = s.doc().undo.undo_len();
    let r = run(&mut s, "steps.show", json!({ "id": two, "active": true }));
    assert_eq!(r["active"], true, "{r}");
    run(&mut s, "steps.show", json!({ "id": 1, "hidden": true }));
    assert!(!s.doc().dirty, "a view change does not dirty");
    assert_eq!(s.doc().undo.undo_len(), undo, "and records no undo step");
    assert_eq!(row(&mut s, 1)["hidden"], true);
    // Undo of the move keeps the view.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.step_view.active, StepId(2));
    assert!(s.doc().document.step_view.hidden.contains(&StepId(1)));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc().document.step_view.active, StepId(2));
    run(&mut s, "steps.show", json!({ "id": 1, "hidden": false }));
    assert_eq!(row(&mut s, 1)["hidden"], false);
    assert_eq!(
        error(&mut s, "steps.show", json!({ "id": 9, "active": true })),
        "Refused: Step 9 does not exist."
    );
}

#[test]
fn move_changes_the_cut_order() {
    let d = dirs();
    let mut s = session(&d);
    let two = add_step(&mut s);
    make_active(&mut s, two);
    let three = add_step(&mut s);
    assert_eq!(order(&mut s), vec![1, two, three]);
    let undo = s.doc().undo.undo_len();
    run(&mut s, "steps.move", json!({ "id": three, "index": 0 }));
    assert_eq!(order(&mut s), vec![three, 1, two]);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), vec![1, two, three]);
    assert!(
        error(&mut s, "steps.move", json!({ "id": three, "index": 3 })).contains("index"),
        "an index past the end is refused"
    );
}

#[test]
fn set_refuses_blade_setting_11() {
    let d = dirs();
    let mut s = session(&d);
    let undo = s.doc().undo.undo_len();
    assert_eq!(
        refused(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 11 })),
        "Blade setting 11 is out of range. Use 1 to 10."
    );
    assert_eq!(
        refused(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 0 })),
        "Blade setting 0 is out of range. Use 1 to 10."
    );
    assert_eq!(s.doc().undo.undo_len(), undo);
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "blade_setting": 6, "name": "Kiss cut", "colour": 4, "pause_before": false, "mat_stays_loaded": false }),
    );
    assert_eq!(r["blade_setting"], 6, "{r}");
    assert_eq!(r["name"], "Kiss cut", "{r}");
    assert_eq!(r["colour"], 4, "{r}");
    assert_eq!(r["pause_before"], false, "{r}");
    assert_eq!(r["mat_stays_loaded"], false, "{r}");
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    // A note is a hand action: it turns the pause back on.
    let r = run(&mut s, "steps.set", json!({ "id": 1, "note": "Weed it." }));
    assert_eq!(r["note"], "Weed it.", "{r}");
    assert_eq!(r["pause_before"], true, "{r}");
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "blade_setting": null }),
    );
    assert_eq!(r["blade_setting"], Value::Null, "{r}");
    // The plotter's ranges, as job.set_overrides checks them.
    assert!(error(&mut s, "steps.set", json!({ "id": 1, "force": 34 })).contains("force 34"));
    assert!(error(&mut s, "steps.set", json!({ "id": 1, "speed": 11 })).contains("speed 11"));
    assert_eq!(
        error(&mut s, "steps.set", json!({ "id": 3, "name": "x" })),
        "Refused: Step 3 does not exist."
    );
}

#[test]
fn job_set_overrides_takes_a_step() {
    let d = dirs();
    let mut s = session(&d);
    let two = add_step(&mut s);
    run(
        &mut s,
        "job.set_overrides",
        json!({ "force": 20, "step": two }),
    );
    assert_eq!(row(&mut s, two)["force"], 20);
    assert_eq!(row(&mut s, 1)["force"], Value::Null);
    // Without a step, the active one.
    make_active(&mut s, two);
    run(&mut s, "job.set_overrides", json!({ "speed": 3 }));
    run(&mut s, "job.set_strategy", json!({ "strategy": "fast" }));
    run(&mut s, "job.set_weeding", json!({ "box": true }));
    let doc = &s.doc().document;
    let (one, two) = (doc.job.steps[0].clone(), doc.job.steps[1].clone());
    assert_eq!((one.speed, two.speed), (None, Some(3)));
    assert_ne!(one.strategy, two.strategy);
    assert!(!one.weed.weed_box && two.weed.weed_box);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent", "step": 1 }),
    );
    assert_eq!(
        s.doc().document.job.steps[0].material_id,
        "adhesive-vinyl-permanent"
    );
    assert!(
        error(
            &mut s,
            "job.set_overrides",
            json!({ "force": 2, "step": 8 })
        )
        .contains("Step 8 does not exist.")
    );
}

#[test]
fn document_state_lists_steps_and_object_steps() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 10.0, 10.0);
    let b = rect(&mut s, "b", 30.0, 10.0, 10.0, 10.0);
    let two = add_step(&mut s);
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [b], "step": two }),
    );
    let st = run(&mut s, "document.state", json!({}));
    let objects = st["objects"].as_array().unwrap();
    let of = |id: u64| objects.iter().find(|o| o["id"] == id).unwrap();
    assert_eq!(of(a)["step"], 1);
    assert_eq!(of(b)["step"], 2);
    assert_eq!(of(a)["projection"], Value::Null);
    let steps = st["steps"].as_array().unwrap();
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[0]["active"], true);
    assert_eq!(steps[1]["objects"], 1);
    assert_eq!(
        steps,
        run(&mut s, "steps.list", json!({}))["steps"]
            .as_array()
            .unwrap()
    );
}

// ---------------------------------------------------------------- the pause

#[test]
fn a_note_forces_the_pause() {
    let d = dirs();
    let mut s = session(&d);
    let two = add_step(&mut s);
    // Same tool and material, the mat stays in: nothing to do by hand.
    assert_eq!(row(&mut s, two)["hand_actions"], json!([]));
    assert_eq!(row(&mut s, two)["hand_action_reason"], Value::Null);
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "pause_before": false }),
    );
    assert_eq!(row(&mut s, two)["pause_before"], false);
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "pause_before": true }),
    );
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "note": "Weed the art." }),
    );
    assert_eq!(
        row(&mut s, two)["hand_actions"],
        json!(["Weed the art.", "Leave the mat in the machine."])
    );
    let why =
        "This step needs you to do what the step's note says first, so FlatCraft has to pause.";
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": two, "pause_before": false })
        ),
        why
    );
    assert_eq!(row(&mut s, two)["pause_before"], true);
    assert_eq!(row(&mut s, two)["hand_action_reason"], why);
    // A note and the pause off in one call: refused too, and nothing changes.
    run(&mut s, "steps.set", json!({ "id": two, "note": "" }));
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": two, "note": "Weed the art.", "pause_before": false })
        ),
        why
    );
    assert_eq!(row(&mut s, two)["note"], "");
    // document.state lists the hand actions too.
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "note": "Weed the art." }),
    );
    let state = run(&mut s, "document.state", json!({}));
    let listed = state["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == two)
        .unwrap()
        .clone();
    assert_eq!(listed["hand_actions"][0], "Weed the art.", "{state}");
}

#[test]
fn a_tool_change_forces_the_pause() {
    let d = dirs();
    let mut s = session(&d);
    let two = run(&mut s, "steps.add", json!({ "tool": "pen" }))["id"]
        .as_u64()
        .unwrap();
    assert_eq!(
        row(&mut s, two)["hand_actions"],
        json!([
            "Take out the blade and put in the pen.",
            "Leave the mat in the machine."
        ])
    );
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": two, "pause_before": false })
        ),
        "This step needs you to swap the tool first, so FlatCraft has to pause."
    );
    // The blade cap: a blade step at 6 after one at 3.
    let three = run(
        &mut s,
        "steps.add",
        json!({ "after": two, "tool": "blade" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "tool": "blade", "blade_setting": 3 }),
    );
    run(
        &mut s,
        "steps.set",
        json!({ "id": three, "blade_setting": 6 }),
    );
    assert_eq!(
        row(&mut s, three)["hand_actions"],
        json!([
            "Turn the blade cap from 3 to 6.",
            "Leave the mat in the machine."
        ])
    );
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": three, "pause_before": false })
        ),
        "This step needs you to turn the blade cap first, so FlatCraft has to pause."
    );
}

#[test]
fn adding_a_note_turns_the_pause_back_on() {
    let d = dirs();
    let mut s = session(&d);
    let two = add_step(&mut s);
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "pause_before": false }),
    );
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "note": "Put on transfer tape." }),
    );
    assert_eq!(row(&mut s, two)["pause_before"], true);
    // A change of the step before that makes a hand action does too.
    run(&mut s, "steps.set", json!({ "id": two, "note": "" }));
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "pause_before": false }),
    );
    assert_eq!(row(&mut s, two)["pause_before"], false);
    let one = order(&mut s)[0];
    run(&mut s, "steps.set", json!({ "id": one, "tool": "pen" }));
    assert_eq!(row(&mut s, two)["pause_before"], true);
    // Undo takes both back in one step.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(row(&mut s, two)["pause_before"], false);
    assert_eq!(row(&mut s, one)["tool"], "blade");
}

#[test]
fn the_refusal_names_the_kind_of_hand_action() {
    let d = dirs();
    let mut s = session(&d);
    let one = order(&mut s)[0];
    let two = add_step(&mut s);
    let reason = |s: &mut Session| row(s, two)["hand_action_reason"].clone();
    // Both blades at one setting, so only the material differs.
    for id in [one, two] {
        run(&mut s, "steps.set", json!({ "id": id, "blade_setting": 3 }));
    }
    // Another material while the mat stays in.
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "material_id": "adhesive-vinyl-permanent" }),
    );
    assert_eq!(
        reason(&mut s),
        "This step needs you to change the material first, so FlatCraft has to pause."
    );
    let first = row(&mut s, one)["material_id"].clone();
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "material_id": first }),
    );
    // The mat comes out after step 1.
    run(
        &mut s,
        "steps.set",
        json!({ "id": one, "mat_stays_loaded": false }),
    );
    assert_eq!(
        reason(&mut s),
        "This step needs you to reload the mat first, so FlatCraft has to pause."
    );
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": two, "pause_before": false })
        ),
        "This step needs you to reload the mat first, so FlatCraft has to pause."
    );
}

#[test]
fn a_colour_change_brings_the_pause_back() {
    for (tool, what) in [("blade", "change the material"), ("pen", "swap the pen")] {
        let d = dirs();
        let mut s = session(&d);
        let one = order(&mut s)[0];
        let red = json!({ "id": one, "tool": tool, "material_colour": "#D62828" });
        run(&mut s, "steps.set", red);
        let add = json!({ "tool": tool, "material_colour": "#D62828" });
        let two = run(&mut s, "steps.add", add)["id"].as_u64().unwrap();
        let off = json!({ "id": two, "pause_before": false });
        run(&mut s, "steps.set", off.clone());
        assert_eq!(row(&mut s, two)["pause_before"], false, "{tool}");
        let blue = json!({ "id": two, "material_colour": "#2563C9" });
        run(&mut s, "steps.set", blue);
        assert_eq!(row(&mut s, two)["pause_before"], true, "{tool}");
        assert_eq!(
            refused(&mut s, "steps.set", off),
            format!("This step needs you to {what} first, so FlatCraft has to pause.")
        );
    }
}

/// What the warm-up cut goes by: only sheets that are surely two may count
/// as two, whatever the person is told to load.
#[test]
fn surely_another_sheet_needs_two_known_colours() {
    use flatcraft_core::document::{Step, Tool};
    use flatcraft_engine::steps::surely_another_sheet;
    let step = |colour: Option<[u8; 3]>| {
        let mut s = Step::new(StepId(1), "Step 1", "vinyl");
        s.material_colour = colour;
        s
    };
    let red = step(Some([0xD6, 0x28, 0x28]));
    let blue = step(Some([0x25, 0x63, 0xC9]));
    let none = step(None);
    let mut mixed = step(None);
    mixed.name = "Mixed colours".into();
    let mut pen = blue.clone();
    pen.tool = Tool::Pen;
    let mut paper = step(None);
    paper.material_id = "paper".into();
    let mut drawn = paper.clone();
    drawn.tool = Tool::Pen;
    for (a, b, two) in [
        (&red, &blue, true),
        (&red, &paper, true),
        (&red, &drawn, true),
        // The same red comes back.
        (&red, &red, false),
        // Nobody knows.
        (&none, &red, false),
        (&none, &none, false),
        (&mixed, &red, false),
        // A pen's colour is no sheet's.
        (&red, &pen, false),
    ] {
        assert_eq!(surely_another_sheet(a, b), two, "{a:?} {b:?}");
        assert_eq!(surely_another_sheet(b, a), two, "{b:?} {a:?}");
    }
}

/// The job leaves out a step with nothing to cut, so it is not the step
/// before either: not its sheet, not its tool and not its mat.
#[test]
fn hand_actions_skip_a_step_with_nothing_to_cut() {
    let d = dirs();
    let mut s = session(&d);
    let one = order(&mut s)[0];
    let red = json!({ "id": one, "material_colour": "#D62828" });
    run(&mut s, "steps.set", red);
    rect(&mut s, "red", 10.0, 10.0, 10.0, 10.0);
    // Empty, and on the way: a blue sheet, or a pen, and the mat comes out.
    let blue = json!({ "after": one, "material_colour": "#2563C9" });
    let empty = run(&mut s, "steps.add", blue)["id"].as_u64().unwrap();
    let cut = rect(&mut s, "blue", 30.0, 10.0, 10.0, 10.0);
    let last = json!({ "after": empty, "material_colour": "#2563C9", "ids": [cut] });
    let last = run(&mut s, "steps.add", last)["id"].as_u64().unwrap();
    let material = s.doc().document.job.primary().material_id.clone();
    let material = common::resolved(&s, &material).name;
    let want = json!([
        format!("The sheet is now {material} in blue."),
        "Leave the mat in the machine."
    ]);
    assert_eq!(row(&mut s, last)["hand_actions"], want);
    for change in [
        json!({ "id": empty, "mat_stays_loaded": false }),
        json!({ "id": empty, "tool": "pen" }),
        json!({ "id": empty, "material_id": "adhesive-vinyl-permanent" }),
    ] {
        run(&mut s, "steps.set", change.clone());
        assert_eq!(row(&mut s, last)["hand_actions"], want, "{change}");
    }
    // The job's check says the same.
    use flatcraft_engine::jobs::check::{hand_actions, setup_after};
    let machine = s.machines.list[0].clone();
    let job = flatcraft_engine::jobs::freeze(&s, s.doc().id(), &machine, None, None)
        .unwrap_or_else(|e| panic!("freeze failed: {e}"));
    assert_eq!(job.steps.len(), 2);
    assert_eq!(json!(hand_actions(&setup_after(&job, 0), &job, 1)), want);
}

#[test]
fn add_with_ids_moves_them_in_one_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    let undo = s.doc().undo.undo_len();
    let r = run(&mut s, "steps.add", json!({ "ids": [a] }));
    let two = r["id"].as_u64().unwrap();
    assert_eq!(r["ids"], json!([a]));
    assert_eq!(step_of(&s, a), two as u32);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), vec![1]);
    assert_eq!(step_of(&s, a), 1);
}

#[test]
fn add_with_ids_and_project_projects_them() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    let undo = s.doc().undo.undo_len();
    let r = run(&mut s, "steps.add", json!({ "ids": [a], "project": true }));
    let two = r["id"].as_u64().unwrap() as u32;
    let p = r["projections"][0].as_u64().unwrap();
    assert_eq!(step_of(&s, a), 1);
    assert_eq!(step_of(&s, p), two);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
}

#[test]
fn a_refused_add_with_ids_adds_no_step() {
    let d = dirs();
    let mut s = session(&d);
    let a = rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    let b = rect(&mut s, "b", 40.0, 10.0, 20.0, 20.0);
    run(&mut s, "object.group", json!({ "ids": [a, b] }));
    let undo = s.doc().undo.undo_len();
    // One object of a group cannot go on its own.
    refused(&mut s, "steps.add", json!({ "ids": [a] }));
    assert_eq!(order(&mut s), vec![1]);
    assert_eq!(s.doc().undo.undo_len(), undo);
}

#[test]
fn a_step_added_after_an_undo_starts_shown() {
    let d = dirs();
    let mut s = session(&d);
    rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    let two = add_step(&mut s);
    make_active(&mut s, two);
    run(&mut s, "steps.show", json!({ "id": two, "hidden": true }));
    // Undo until step 2 is gone: the view keeps no trace of it.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(order(&mut s), vec![1]);
    let view = &s.doc().document.step_view;
    assert!(view.hidden.is_empty(), "{view:?}");
    assert_eq!(view.active, StepId(1), "{view:?}");
    // The new step gets id 2 again and is shown, and step 1 stays active.
    let again = add_step(&mut s);
    assert_eq!(again, two);
    assert_eq!(row(&mut s, again)["hidden"], false);
    assert_eq!(row(&mut s, again)["active"], false);
    // Redo after an undo of the new step keeps the view clean too.
    run(&mut s, "edit.undo", json!({}));
    run(&mut s, "edit.redo", json!({}));
    assert!(s.doc().document.step_view.hidden.is_empty());
}

#[test]
fn a_new_step_clears_a_stale_view_of_its_id() {
    let d = dirs();
    let mut s = session(&d);
    rect(&mut s, "a", 10.0, 10.0, 20.0, 20.0);
    // A view that names a step the job does not have (as a file or an
    // older state may leave it).
    let view = &mut s.doc_mut().document.step_view;
    view.hidden.insert(StepId(2));
    view.active = StepId(2);
    let two = add_step(&mut s);
    assert_eq!(two, 2);
    assert_eq!(row(&mut s, two)["hidden"], false);
    assert_eq!(row(&mut s, two)["active"], false);
}

#[test]
fn steps_apply_changes_several_steps_in_one_undo_step() {
    let d = dirs();
    let mut s = session(&d);
    let two = add_step(&mut s);
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "steps.apply",
        json!({ "steps": [ { "id": 1, "speed": 3 }, { "id": two, "force": 20 } ] }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    let rows = r["steps"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{r}");
    assert_eq!(rows[0]["id"], 1);
    assert_eq!(rows[0]["speed"], 3);
    assert_eq!(rows[1]["id"], two);
    assert_eq!(rows[1]["force"], 20);
    assert_eq!(row(&mut s, 1)["speed"], 3);
    assert_eq!(row(&mut s, two)["force"], 20);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(row(&mut s, 1)["speed"], Value::Null);
    assert_eq!(row(&mut s, two)["force"], Value::Null);
    // Only the step settings of steps.set, and 1 to 100 items.
    assert!(
        s.execute(
            "steps.apply",
            json!({ "steps": [ { "id": 1, "name": "x" } ] }),
            Origin::User
        )
        .is_err()
    );
    assert!(
        s.execute("steps.apply", json!({ "steps": [] }), Origin::User)
            .is_err()
    );
    let many: Vec<Value> = (0..101).map(|_| json!({ "id": 1, "speed": 2 })).collect();
    assert!(
        s.execute("steps.apply", json!({ "steps": many }), Origin::User)
            .is_err()
    );
    assert_eq!(row(&mut s, 1)["speed"], Value::Null);
}

#[test]
fn steps_apply_refuses_all_when_one_item_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let two = add_step(&mut s);
    let undo = s.doc().undo.undo_len();
    assert!(
        s.execute(
            "steps.apply",
            json!({ "steps": [ { "id": 1, "speed": 3 }, { "id": two, "force": 99 } ] }),
            Origin::User,
        )
        .is_err()
    );
    assert_eq!(row(&mut s, 1)["speed"], Value::Null);
    assert_eq!(s.doc().undo.undo_len(), undo);
    // A step that is not there refuses the whole call too.
    assert_eq!(
        refused(
            &mut s,
            "steps.apply",
            json!({ "steps": [ { "id": 1, "speed": 3 }, { "id": 42, "speed": 3 } ] }),
        ),
        "Step 42 does not exist."
    );
    assert_eq!(row(&mut s, 1)["speed"], Value::Null);
    assert_eq!(s.doc().undo.undo_len(), undo);
}

#[test]
fn steps_apply_applies_an_id_given_twice_in_order() {
    let d = dirs();
    let mut s = session(&d);
    let undo = s.doc().undo.undo_len();
    run(
        &mut s,
        "steps.apply",
        json!({ "steps": [ { "id": 1, "speed": 3, "force": 7 }, { "id": 1, "speed": 4 } ] }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    // The second item wins where both set a value.
    assert_eq!(row(&mut s, 1)["speed"], 4);
    assert_eq!(row(&mut s, 1)["force"], 7);
}

const BAD_MATERIAL_COLOUR: &str = "material_colour must look like #RRGGBB.";

#[test]
fn steps_set_takes_and_clears_a_material_colour() {
    let d = dirs();
    let mut s = session(&d);
    assert_eq!(row(&mut s, 1)["material_colour"], Value::Null);
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "material_colour": "#d62828" }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(r["material_colour"], "#D62828", "{r}");
    assert_eq!(row(&mut s, 1)["material_colour"], "#D62828");
    assert_eq!(
        s.doc().document.job.primary().material_colour,
        Some([0xD6, 0x28, 0x28])
    );
    // Left out, it stays.
    run(&mut s, "steps.set", json!({ "id": 1, "name": "Red sheet" }));
    assert_eq!(row(&mut s, 1)["material_colour"], "#D62828");
    // null clears it, in one undo step of its own.
    let undo = s.doc().undo.undo_len();
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "material_colour": null }),
    );
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(r["material_colour"], Value::Null, "{r}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(row(&mut s, 1)["material_colour"], "#D62828");
    // Anything else is refused and changes nothing.
    let undo = s.doc().undo.undo_len();
    for bad in ["#12", "red", "D62828", "#GG0000", "#D628280"] {
        match s.execute(
            "steps.set",
            json!({ "id": 1, "material_colour": bad }),
            Origin::User,
        ) {
            Err(CommandError::InvalidParams(why)) => assert_eq!(why, BAD_MATERIAL_COLOUR, "{bad}"),
            other => panic!("{bad}: {other:?}"),
        }
    }
    assert_eq!(s.doc().undo.undo_len(), undo);
    assert_eq!(row(&mut s, 1)["material_colour"], "#D62828");
}

#[test]
fn steps_add_takes_a_material_colour() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "material_colour": "#F4C430" }),
    );
    // A new step does not take the colour of the step it follows.
    let plain = run(&mut s, "steps.add", json!({}));
    assert_eq!(plain["material_colour"], Value::Null, "{plain}");
    let blue = run(&mut s, "steps.add", json!({ "material_colour": "#2563C9" }));
    assert_eq!(blue["material_colour"], "#2563C9", "{blue}");
    // A bad colour adds no step.
    let steps = order(&mut s).len();
    assert!(
        error(&mut s, "steps.add", json!({ "material_colour": "#12" }))
            .contains(BAD_MATERIAL_COLOUR)
    );
    assert_eq!(order(&mut s).len(), steps);
}

// ------------------------------------------------- the tool of a step

const GPGL: &str = "file-output-gpgl-cameo2";

/// File Output, a Cameo 2 to the material data.
fn file_output(d: &common::Dirs) -> (Session, MachineId) {
    let mut s = session(d);
    let m = s.machines.for_profile(GPGL).unwrap().id.clone();
    run(&mut s, "job.set_plotter", json!({ "id": GPGL }));
    (s, m)
}

fn pen(s: &mut Session, m: &MachineId, name: &str, speed: u8, force: u8) -> String {
    let new = NewTool::Pen {
        name: name.into(),
        speed,
        force,
    };
    s.add_tool(m, new, None).unwrap()
}

fn blade(s: &mut Session, m: &MachineId, angle_deg: f64, name: &str) -> String {
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg,
        offset_mm: 0.4,
        name: name.into(),
    };
    s.add_tool(m, new, None).unwrap()
}

/// Speed and force of a row.
fn values(r: &Value) -> (Value, Value) {
    (r["speed"].clone(), r["force"].clone())
}

#[test]
fn a_new_pen_step_takes_the_last_pen() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    let none = run(&mut s, "steps.add", json!({ "tool": "pen" }));
    assert_eq!(values(&none), (json!(5), json!(10)), "no pen was used yet");
    assert_eq!(none["tool_id"], Value::Null, "{none}");
    // Used last, also after a blade went back in.
    s.put_tool_in(&m, &gel).unwrap();
    s.put_tool_in(&m, "silhouette-ratchet").unwrap();
    let r = run(&mut s, "steps.add", json!({ "tool": "pen" }));
    assert_eq!(r["tool_id"], json!(gel), "{r}");
    assert_eq!(r["tool_name"], "Gel", "{r}");
    assert_eq!(values(&r), (json!(3), json!(7)), "{r}");
    // A step that becomes a pen step is a new pen step too.
    let id = run(&mut s, "steps.add", json!({}))["id"].clone();
    let r = run(&mut s, "steps.set", json!({ "id": id, "tool": "pen" }));
    assert_eq!(r["tool_id"], json!(gel), "{r}");
    assert_eq!(values(&r), (json!(3), json!(7)), "{r}");
    // The pen is not in the list any more.
    s.remove_tool(&m, &gel).unwrap();
    let r = run(&mut s, "steps.add", json!({ "tool": "pen" }));
    assert_eq!(r["tool_id"], Value::Null, "{r}");
    assert_eq!(values(&r), (json!(5), json!(10)), "{r}");
}

#[test]
fn picking_a_pen_writes_its_values() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let undo = s.doc().undo.undo_len();
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool_id": gel }));
    assert_eq!(s.doc().undo.undo_len(), undo + 1, "one undo step");
    assert_eq!(values(&r), (json!(3), json!(7)), "{r}");
    let step = &s.doc().document.job.steps[0];
    assert_eq!(step.tool_id.as_deref(), Some(gel.as_str()));
    assert_eq!(step.tool_name, "Gel");
    let like = step.tool_like.clone().unwrap();
    assert_eq!((like.speed, like.force), (Some(3), Some(7)));
    // A value given in the same call counts over the pen's.
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": gel, "force": 9 }),
    );
    assert_eq!(values(&r), (json!(3), json!(9)), "{r}");
    // By its name, capitals and spaces aside; the id is stored. Picking
    // it again brings the pen's values back.
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool_id": "  gel " }));
    assert_eq!(r["tool_id"], json!(gel), "{r}");
    assert_eq!(values(&r), (json!(3), json!(7)), "{r}");
    // null: a pen without a name, with the values the step has.
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool_id": null }));
    assert_eq!(r["tool_id"], Value::Null, "{r}");
    assert_eq!(r["tool_name"], Value::Null, "{r}");
    assert_eq!(values(&r), (json!(3), json!(7)), "{r}");
    // steps.add picks one too.
    let r = run(
        &mut s,
        "steps.add",
        json!({ "tool": "pen", "tool_id": "Gel" }),
    );
    assert_eq!(r["tool_id"], json!(gel), "{r}");
    assert_eq!(values(&r), (json!(3), json!(7)), "{r}");
}

#[test]
fn a_changed_pen_changes_no_project() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel }),
    );
    let before = s.doc().document.job.clone();
    s.change_tool(&m, &gel, ToolChange::Force(12)).unwrap();
    assert_eq!(s.doc().document.job, before);
    assert_eq!(row(&mut s, 1)["force"], 7);
}

#[test]
fn keep_for_this_pen() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel, "speed": 2, "force": 15 }),
    );
    let doc = s.doc().id();
    let (job, undo) = (s.doc().document.job.clone(), s.doc().undo.undo_len());
    s.keep_for_pen(doc, StepId(1)).unwrap();
    let tool = |s: &Session| s.machines.get(&m).unwrap().tool(&gel).cloned().unwrap();
    assert_eq!((tool(&s).speed, tool(&s).force), (Some(2), Some(15)));
    // Nothing of the step changes but what null brings back.
    let mut kept = job.clone();
    let like = kept.steps[0].tool_like.as_mut().unwrap();
    (like.speed, like.force) = (Some(2), Some(15));
    assert_eq!(s.doc().document.job, kept);
    assert_eq!(s.doc().undo.undo_len(), undo);
    // It is in the file.
    let file = Machines::read(d.config.path()).unwrap();
    assert_eq!(file.get(&m).unwrap().tool(&gel).unwrap().force, Some(15));
    // null brings back what the pen had when it was picked.
    run(&mut s, "steps.set", json!({ "id": 1, "force": null }));
    run(&mut s, "steps.set", json!({ "id": 1, "speed": 4 }));
    s.keep_for_pen(doc, StepId(1)).unwrap();
    assert_eq!((tool(&s).speed, tool(&s).force), (Some(4), Some(15)));
    // Out of the range of the machine: nothing is kept.
    s.doc_mut().document.job.steps[0].force = Some(38);
    assert!(
        s.keep_for_pen(doc, StepId(1))
            .unwrap_err()
            .contains("force")
    );
    assert_eq!(tool(&s).force, Some(15));
    // Only for a pen step with a pen of the list.
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": null, "speed": 4 }),
    );
    assert_eq!(
        s.keep_for_pen(doc, StepId(1)).unwrap_err(),
        "This step draws with no pen of the list of this machine."
    );
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    assert_eq!(
        s.keep_for_pen(doc, StepId(1)).unwrap_err(),
        "This step draws with no pen of the list of this machine."
    );
}

#[test]
fn a_pen_step_with_a_blade_id_is_refused() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let before = s.doc().document.job.clone();
    assert_eq!(
        refused(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty })),
        "60° blade is a blade, and this step draws with a pen. Set tool to blade, or give a pen."
    );
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": 1, "tool": "blade", "tool_id": "Gel" })
        ),
        "Gel is a pen, and this step cuts with a blade. Set tool to pen, or give a blade."
    );
    assert_eq!(s.doc().document.job, before, "nothing changed");
    assert_eq!(
        refused(&mut s, "steps.add", json!({ "tool_id": gel })),
        "Gel is a pen, and this step cuts with a blade. Set tool to pen, or give a blade."
    );
    assert_eq!(s.doc().document.job, before, "no step was added");
    assert_eq!(
        refused(&mut s, "steps.set", json!({ "id": 1, "tool_id": "Biro" })),
        "This machine has no tool \"Biro\". machines.list names its tools."
    );
}

#[test]
fn an_id_wins_and_a_name_of_two_tools_is_refused() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let a = pen(&mut s, &m, "Gel pen", 3, 7);
    let b = pen(&mut s, &m, "Ink", 4, 8);
    // A hand edit gave two pens one name.
    let at = |s: &mut Session, id: &str, name: &str| {
        let machine = s.machines.list.iter_mut().find(|x| x.id == m).unwrap();
        let tool = machine.tools.iter_mut().find(|t| t.id == id).unwrap();
        tool.name = name.into();
    };
    at(&mut s, &b, "gel  PEN");
    let why = refused(
        &mut s,
        "steps.add",
        json!({ "tool": "pen", "tool_id": "Gel pen" }),
    );
    assert_eq!(
        why,
        format!(
            "Two tools are called \"Gel pen\": Gel pen ({a}) and gel  PEN ({b}). Give the id of the one you mean."
        )
    );
    // A name that is the id of another tool: the id wins.
    at(&mut s, &b, &a);
    let r = run(&mut s, "steps.add", json!({ "tool": "pen", "tool_id": a }));
    assert_eq!(r["tool_id"], json!(a), "{r}");
}

#[test]
fn switching_blade_and_pen_drops_the_tool() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    assert!(s.doc().document.job.steps[0].tool_like.is_some());
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(r["tool_id"], Value::Null, "{r}");
    let step = &s.doc().document.job.steps[0];
    assert_eq!((&step.tool_id, &step.tool_like), (&None, &None));
    assert_eq!(step.tool_name, "");
    // A pen's speed and force never stay on a blade.
    let gel = pen(&mut s, &m, "Gel", 3, 30);
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": gel }));
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
    assert_eq!(r["tool_id"], Value::Null, "{r}");
    // Nor do they go along into a new blade step.
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel }),
    );
    let r = run(&mut s, "steps.add", json!({ "after": 1 }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
}

#[test]
fn a_typed_force_stays_with_the_blade_it_was_typed_for() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let forty = blade(&mut s, &m, 45.0, "45° blade");
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": forty }));
    // As a file of before has it: a force that names no blade.
    run(&mut s, "steps.set", json!({ "id": 1, "force": 20 }));
    s.doc_mut().document.job.steps[0].values_for = None;
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    assert_eq!(r["force"], 20, "no value changes silently: {r}");
    assert_eq!(
        r["values_for"],
        Value::Null,
        "no blade is named by guess: {r}"
    );
    assert_eq!(
        r["values_note"],
        "The force of this step was set by hand, and FlatCraft does not know for which blade. The step cuts with the 60° blade. Tell the person, and try a small test cut. To get a suggestion for this blade, remove it with null."
    );
    // A new step takes the values, and no blade with them.
    let r = run(&mut s, "steps.add", json!({ "after": 1, "tool_id": forty }));
    assert_eq!(r["values_for"], Value::Null, "{r}");
    assert!(
        r["values_note"].as_str().unwrap().contains("45° blade"),
        "{r}"
    );
    run(&mut s, "steps.set", json!({ "id": 1, "speed": 4 }));
    let r = run(&mut s, "steps.set", json!({ "id": 1, "force": 19 }));
    assert_eq!(r["values_for"], "60° blade", "typed again: {r}");
    assert_eq!(r["values_note"], Value::Null, "{r}");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": forty }));
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    assert_eq!(r["values_note"], Value::Null, "{r}");
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool_id": forty }));
    assert_eq!(
        r["values_note"],
        "The speed and force of this step were set for the 60° blade, and the step cuts with the 45° blade. Tell the person, and try a small test cut. To get a suggestion for this blade, remove them with null."
    );
    // Typed with the blade: they are for it.
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": forty, "force": 14 }),
    );
    assert_eq!(r["values_for"], "45° blade", "{r}");
    assert_eq!(r["values_note"], Value::Null, "{r}");
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": sixty, "force": 12 }),
    );
    assert_eq!(r["values_for"], "60° blade", "{r}");
    assert_eq!(r["values_note"], Value::Null, "{r}");
    // Back to Automatic: the blade in the machine, the ratchet one.
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool_id": null }));
    assert_eq!(r["values_for"], "60° blade", "{r}");
    assert!(
        r["values_note"].as_str().unwrap().contains("Ratchet"),
        "{r}"
    );
    // A new step takes the values with their blade.
    let r = run(&mut s, "steps.add", json!({ "after": 1, "tool_id": forty }));
    assert_eq!(r["values_for"], "60° blade", "{r}");
    assert!(r["values_note"].is_string(), "{r}");
}

#[test]
fn a_step_without_a_picked_blade_says_which_it_takes() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    // One blade: nothing to say.
    let r = row(&mut s, 1);
    assert_eq!(
        (&r["tool_id"], &r["tool_note"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(r["tool_name"], Value::Null, "{r}");
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    s.put_tool_in(&m, &sixty).unwrap();
    let r = row(&mut s, 1);
    assert_eq!(r["tool_id"], Value::Null, "{r}");
    assert_eq!(r["uses_tool_id"], json!(sixty), "{r}");
    assert_eq!(r["tool_name"], "60° blade", "{r}");
    let note = "No blade is picked for this step, so it cuts with the 60° blade, the one that was last in the machine. The start check names it, and asks for it when another tool is in then. Tell the person which blade that is. If another blade goes in before the job is sent, the step cuts with that one. Pick one with tool_id to be sure.";
    assert_eq!(r["tool_note"], note);
    import_svg(&mut s, "square", RECT);
    let preview = run(&mut s, "job.preview", json!({}));
    assert_eq!(preview["tool"]["id"], json!(sixty), "{preview}");
    assert_eq!(preview["tool"]["note"], note, "{preview}");
}

#[test]
fn an_unknown_pen_draws_with_the_step() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    let job = &mut s.doc_mut().document.job.steps[0];
    job.tool = Tool::Pen;
    job.speed = Some(2);
    job.force = Some(9);
    job.tool_id = Some("pen-of-another-computer".into());
    job.tool_name = "Fineliner 0.4".into();
    job.tool_like = Some(ToolLike {
        speed: Some(4),
        force: Some(11),
        ..ToolLike::default()
    });
    let r = row(&mut s, 1);
    assert_eq!(values(&r), (json!(2), json!(9)), "{r}");
    assert_eq!(r["tool_name"], "Fineliner 0.4", "{r}");
    assert_eq!(r["uses_tool_id"], Value::Null, "{r}");
    assert_eq!(
        r["tool_note"],
        "This machine has no pen like Fineliner 0.4. The step draws with its own speed and force. Ask the person to put in Fineliner 0.4."
    );
    // The stored id echoed back is no change and no refusal.
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": "pen-of-another-computer" }),
    );
    assert_eq!(r["tool_name"], "Fineliner 0.4", "{r}");
    // With another pen in the machine the check asks for this one.
    s.put_tool_in(&m, &gel).unwrap();
    let r = run(
        &mut s,
        "steps.add",
        json!({ "after": 1, "tool": "pen", "tool_id": gel }),
    );
    run(&mut s, "steps.move", json!({ "id": r["id"], "index": 0 }));
    assert_eq!(
        row(&mut s, 1)["hand_actions"],
        json!([
            "Take out Gel and put in Fineliner 0.4.",
            "Leave the mat in the machine."
        ])
    );
}

#[test]
fn a_similar_pen_keeps_the_steps_values() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    let step = &mut s.doc_mut().document.job.steps[0];
    step.tool = Tool::Pen;
    step.speed = Some(2);
    step.force = Some(9);
    step.tool_id = Some("pen-of-another-computer".into());
    step.tool_name = "GEL".into();
    step.tool_like = Some(ToolLike {
        speed: Some(2),
        force: Some(9),
        ..ToolLike::default()
    });
    let r = row(&mut s, 1);
    assert_eq!(r["uses_tool_id"], json!(gel), "{r}");
    assert_eq!(r["tool_name"], "Gel", "{r}");
    assert_eq!(values(&r), (json!(2), json!(9)), "{r}");
    assert_eq!(
        r["tool_note"],
        Value::Null,
        "the same name says nothing: {r}"
    );
    // Found by its values only: the line says which one is taken.
    s.change_tool(&m, &gel, ToolChange::Name("Biro".into()))
        .unwrap();
    s.change_tool(&m, &gel, ToolChange::Speed(2)).unwrap();
    s.change_tool(&m, &gel, ToolChange::Force(9)).unwrap();
    let r = row(&mut s, 1);
    assert_eq!(r["uses_tool_id"], json!(gel), "{r}");
    assert_eq!(
        r["tool_note"],
        "This project used GEL. Biro is the closest one here."
    );
}

/// The speed and force of the step at `i`, as the document has them.
fn own(s: &Session, i: usize) -> (Option<u8>, Option<u8>) {
    let step = &s.doc().document.job.steps[i];
    (step.speed, step.force)
}

#[test]
fn a_picked_pen_never_has_an_empty_speed_or_force() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel }),
    );
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-heavy" }),
    );
    assert_eq!(own(&s, 0), (Some(3), Some(7)), "a material after the pen");
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "speed": 2, "force": 15 }),
    );
    let r = run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": null, "force": null }),
    );
    assert_eq!((&r["speed"], &r["force"]), (&json!(3), &json!(7)), "{r}");
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "speed": 2, "force": 15 }),
    );
    let r = run(&mut s, "job.set_overrides", json!({ "clear": true }));
    assert_eq!((&r["speed"], &r["force"]), (&json!(3), &json!(7)), "{r}");
}

#[test]
fn a_picked_pen_stays_inside_the_ranges_of_the_plotter() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel }),
    );
    // Picked on a plotter that presses harder, the Cameo 5 with 1-40.
    let step = &mut s.doc_mut().document.job.steps[0];
    step.tool_like.as_mut().unwrap().force = Some(38);
    step.force = Some(38);
    run(&mut s, "job.set_plotter", json!({ "id": GPGL }));
    assert_eq!(own(&s, 0), (Some(3), Some(33)));
}

#[test]
fn leaving_a_pen_step_clears_its_values_on_a_machine_with_a_list() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel }),
    );
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": null }));
    let r = run(&mut s, "steps.add", json!({ "after": 1 }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
    // A pen step nobody picked a pen for.
    let id = run(&mut s, "steps.add", json!({ "tool": "pen" }))["id"].clone();
    let r = run(&mut s, "steps.add", json!({ "after": id }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
    let r = run(&mut s, "steps.set", json!({ "id": id, "tool": "blade" }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
}

/// A change of the kind of tool never takes values along, also on a machine
/// without a list of tools.
#[test]
fn a_change_between_blade_and_pen_keeps_no_values_without_a_list() {
    let d = dirs();
    let (mut s, _) = file_output(&d);
    let all = |s: &Session, i: usize| {
        let x = &s.doc().document.job.steps[i];
        (
            x.speed,
            x.force,
            x.passes,
            x.blade_setting,
            x.values_for.clone(),
        )
    };
    let none = (None, None, None, None, None);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "speed": 2, "force": 25, "passes": 2, "blade_setting": 4 }),
    );
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(values(&r), (json!(5), json!(10)), "{r}");
    assert_eq!(all(&s, 0), (Some(5), Some(10), None, None, None));
    // A blade step after it takes the values of the material.
    run(&mut s, "steps.set", json!({ "id": 1, "passes": 3 }));
    let r = run(&mut s, "steps.add", json!({ "after": 1 }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
    assert_eq!(all(&s, 1), none);
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    assert_eq!(values(&r), (Value::Null, Value::Null), "{r}");
    assert_eq!(all(&s, 0), none);
    // What the same call gives counts, and the same tool again changes
    // nothing.
    let both = json!({ "id": 1, "tool": "pen", "force": 12 });
    let r = run(&mut s, "steps.set", both);
    assert_eq!(values(&r), (json!(5), json!(12)), "{r}");
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(values(&r), (json!(5), json!(12)), "{r}");
}

#[test]
fn a_blade_step_that_becomes_a_pen_starts_a_new_pen_step() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "force": 25, "speed": 2 }),
    );
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(values(&r), (json!(5), json!(10)), "no pen was used: {r}");
    assert_eq!(r["values_for"], Value::Null, "{r}");
    s.put_tool_in(&m, &gel).unwrap();
    s.put_tool_in(&m, "silhouette-ratchet").unwrap();
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    run(&mut s, "steps.set", json!({ "id": 1, "force": 25 }));
    let r = run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(r["tool_id"], json!(gel), "{r}");
    assert_eq!(values(&r), (json!(3), json!(7)), "{r}");
}

#[test]
fn a_machine_without_a_list_says_that_a_force_is_of_another_blade() {
    let d = dirs();
    let (mut s, _) = file_output(&d);
    let step = &mut s.doc_mut().document.job.steps[0];
    step.force = Some(20);
    step.tool_id = Some("blade-of-another-computer".into());
    step.tool_name = "Flock".into();
    step.values_for = Some("blade-of-another-computer".into());
    let r = row(&mut s, 1);
    assert_eq!(
        r["values_note"],
        "The force of this step was set for the Flock, and this machine cuts with another blade. Tell the person, and try a small test cut. To get a suggestion for this blade, remove it with null."
    );
    // The blade of the machine itself says nothing.
    s.doc_mut().document.job.steps[0].values_for = Some("silhouette-ratchet".into());
    assert_eq!(row(&mut s, 1)["values_note"], Value::Null);
}

/// A blade step with a force typed for a blade picked on another computer.
fn from_elsewhere(s: &mut Session, name: &str, angle_deg: f64) {
    let step = &mut s.doc_mut().document.job.steps[0];
    step.force = Some(20);
    step.tool_id = Some("blade-of-another-computer".into());
    step.tool_name = name.into();
    step.tool_like = Some(ToolLike {
        angle_deg: Some(angle_deg),
        offset_mm: Some(0.4),
        ..ToolLike::default()
    });
    step.values_for = Some("blade-of-another-computer".into());
}

#[test]
fn a_blade_from_elsewhere_is_named_as_the_file_has_it() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    // No blade here is like a 30 degree one.
    from_elsewhere(&mut s, "Fine detail", 30.0);
    let r = row(&mut s, 1);
    assert_eq!(
        r["values_note"],
        "The force of this step was set for the Fine detail, and the step cuts with the Ratchet blade. Tell the person, and try a small test cut. To get a suggestion for this blade, remove it with null.",
        "{r}"
    );
    assert_eq!(
        r["tool_note"],
        "This project used Fine detail. This machine has no blade like it, so the step cuts with the Ratchet blade."
    );
    // The same name and angle: the blade here is taken for it.
    from_elsewhere(&mut s, "60°  Blade", 60.0);
    let r = row(&mut s, 1);
    assert_eq!(r["uses_tool_id"], json!(sixty), "{r}");
    assert_eq!(r["values_note"], Value::Null, "{r}");
    // A blade that was in this list and is not any more.
    let thirty = blade(&mut s, &m, 30.0, "30° blade");
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": thirty, "force": 9 }),
    );
    s.remove_tool(&m, &thirty).unwrap();
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let r = row(&mut s, 1);
    assert_eq!(r["values_for"], "a blade you removed", "{r}");
}

#[test]
fn a_blade_of_the_same_name_with_another_angle_is_said() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let flock = blade(&mut s, &m, 45.0, "Flock");
    from_elsewhere(&mut s, "Flock", 60.0);
    let r = row(&mut s, 1);
    assert_eq!(r["uses_tool_id"], json!(flock), "{r}");
    assert_eq!(
        r["tool_note"],
        "This project used a 60° blade called Flock. The Flock here is a 45° blade, and this step cuts with it."
    );
    assert!(r["values_note"].is_string(), "{r}");
}

#[test]
fn the_engine_keeps_the_advice_to_the_commands() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    s.put_tool_in(&m, &sixty).unwrap();
    let preset = s.profiles.plotter(GPGL).unwrap();
    let step = s.doc().document.job.steps[0].clone();
    let note = s.tool_note(&step, &preset, Some(&m)).unwrap();
    assert!(!note.contains("Tell the person"), "{note}");
    assert!(!note.contains("tool_id"), "{note}");
}

#[test]
fn set_overrides_says_whose_values_they_are() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    let r = run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    assert_eq!(r["values_for"], "Ratchet blade", "{r}");
    assert_eq!(r["values_note"], Value::Null, "{r}");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let r = run(&mut s, "job.set_overrides", json!({ "speed": 3 }));
    assert_eq!(r["values_for"], "Ratchet blade", "the force decides: {r}");
    assert!(r["values_note"].is_string(), "{r}");
}

#[test]
fn an_empty_tool_id_is_refused() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    blade(&mut s, &m, 60.0, "60° blade");
    for empty in ["", "  "] {
        assert_eq!(
            refused(&mut s, "steps.set", json!({ "id": 1, "tool_id": empty })),
            "tool_id is empty. Give the id or the name of a tool, or null to pick none."
        );
    }
}

#[test]
fn a_picked_blade_keeps_its_offset() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let like = s.doc().document.job.steps[0].tool_like.clone().unwrap();
    assert_eq!((like.angle_deg, like.offset_mm), (Some(60.0), Some(0.4)));
}

#[test]
fn a_machine_without_a_list_has_no_tool_to_pick() {
    let d = dirs();
    let (mut s, _) = file_output(&d);
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": 1, "tool_id": "60° blade" })
        ),
        flatcraft_engine::step_tools::NO_LIST
    );
}

#[test]
fn a_tool_of_a_newer_flatcraft_cannot_be_picked() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Laser", 3, 7);
    let machine = s.machines.list.iter_mut().find(|x| x.id == m).unwrap();
    let tool = machine.tools.iter_mut().find(|t| t.id == gel).unwrap();
    tool.kind = "laser".into();
    assert_eq!(
        refused(&mut s, "steps.set", json!({ "id": 1, "tool_id": gel })),
        "Laser needs a newer FlatCraft."
    );
}

#[test]
fn a_preview_of_nothing_still_names_the_tool() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let r = run(&mut s, "job.preview", json!({}));
    assert_eq!(r["ready"], false, "{r}");
    assert_eq!(r["tool"]["id"], json!(sixty), "{r}");
}

#[test]
fn a_material_leaves_the_values_of_a_picked_pen() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let gel = pen(&mut s, &m, "Gel", 3, 7);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "tool_id": gel, "speed": 2, "force": 15 }),
    );
    let r = run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-heavy" }),
    );
    assert_eq!(r["cleared_overrides"], json!([]), "{r}");
    assert_eq!(own(&s, 0), (Some(2), Some(15)));
    // Kept for the pen, null gives them back.
    let doc = s.doc().id();
    let undo = s.doc().undo.undo_len();
    s.keep_for_pen(doc, StepId(1)).unwrap();
    assert_eq!(s.doc().undo.undo_len(), undo, "no undo step");
    let r = run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": null, "force": null }),
    );
    assert_eq!((&r["speed"], &r["force"]), (&json!(2), &json!(15)), "{r}");
    // Passes are the material's matter also for a pen step.
    run(&mut s, "job.set_overrides", json!({ "passes": 2 }));
    let r = run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    assert_eq!(r["cleared_overrides"], json!(["passes"]), "{r}");
}

/// The same number given again says which blade it is for.
#[test]
fn a_value_given_again_is_of_the_blade_of_now() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    blade(&mut s, &m, 60.0, "60° blade");
    for command in ["job.set_overrides", "steps.set"] {
        let step = &mut s.doc_mut().document.job.steps[0];
        step.force = Some(20);
        step.values_for = None;
        assert!(row(&mut s, 1)["values_note"].is_string());
        let mut what = json!({ "force": 20 });
        if command == "steps.set" {
            what["id"] = json!(1);
        }
        run(&mut s, command, what);
        let r = row(&mut s, 1);
        assert_eq!(r["values_for"], "Ratchet blade", "{command}: {r}");
        assert_eq!(r["values_note"], Value::Null, "{command}: {r}");
    }
}

#[test]
fn a_blade_without_a_cap_takes_no_cap_setting() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 3 }));
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let before = s.doc().document.job.clone();
    let why = "This blade has no numbered cap. If yours has one, turn on Has a numbered cap for it in Machines. If not, set the blade by hand and write it in the step's note.";
    for (command, what) in [
        ("steps.set", json!({ "id": 1, "blade_setting": 4 })),
        (
            "steps.apply",
            json!({ "steps": [{ "id": 1, "blade_setting": 4 }] }),
        ),
    ] {
        assert_eq!(refused(&mut s, command, what), why);
    }
    assert_eq!(s.doc().document.job, before, "it stays for the way back");
    // Picked in the same call counts.
    assert_eq!(
        refused(
            &mut s,
            "steps.set",
            json!({ "id": 1, "tool_id": sixty, "blade_setting": 4 })
        ),
        why
    );
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool_id": "silhouette-ratchet", "blade_setting": 4 }),
    );
    run(&mut s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    let r = run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "blade_setting": null }),
    );
    assert_eq!(r["blade_setting"], Value::Null, "{r}");
}

#[test]
fn the_hand_actions_turn_no_cap_a_blade_does_not_have() {
    let d = dirs();
    let (mut s, m) = file_output(&d);
    let sixty = blade(&mut s, &m, 60.0, "60° blade");
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let id = run(&mut s, "steps.add", json!({ "after": 1, "tool": "blade" }))["id"].clone();
    let n = id.as_u64().unwrap() as u32;
    let step = s.doc_mut().document.job.step_mut(StepId(n)).unwrap();
    step.blade_setting = Some(3);
    step.tool_id = Some(sixty);
    let lines = row(&mut s, n.into())["hand_actions"].to_string();
    assert!(lines.contains("put in the 60° blade."), "{lines}");
    assert!(!lines.contains("set to"), "{lines}");
}

#[test]
fn a_blade_nobody_knows_has_no_raw_id() {
    let d = dirs();
    let (s, m) = file_output(&d);
    assert_eq!(s.blade_name(Some(&m), "first-blade"), "another blade");
}
