//! The settings of a step in the window: the Job panel edits the active
//! step (its name, colour, tool, note, pause and mat, and its material and
//! cut values), and the Cut workspace plans the active step, with a step
//! picker and the time of each step and of the whole job. With one step
//! both panels look as before.

mod common;
use common::RunPlan;

use common::prepare::type_into;
use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::inspector::job;
use flatcraft_core::document::{Step, StepId, Tool};
use flatcraft_engine::prefs::PanelUser;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn exec(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn step(s: &SharedSession, id: u32) -> Step {
    s.lock()
        .unwrap()
        .doc()
        .document
        .job
        .step(StepId(id))
        .unwrap()
        .clone()
}

fn active_step(s: &SharedSession) -> u32 {
    s.lock().unwrap().doc().document.active_step().0
}

fn has(h: &AppHarness, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// A square `a` in step 1 and a square `b` in a new step 2, which is
/// active. Nothing selected; the right panel is open.
fn two_steps(s: &SharedSession) -> (u64, u64) {
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    let a = import_square(s);
    let b = import_square(s);
    exec(
        s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 60.0, "dy_mm": 0.0 }),
    );
    exec(s, "steps.add", json!({}));
    exec(s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    exec(s, "steps.show", json!({ "id": 2, "active": true }));
    exec(s, "object.select", json!({ "ids": [] }));
    (a, b)
}

fn prepare(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let mut h = harness_sized(dir, s.clone(), [1400.0, 1100.0], 8, |a| a);
    to_prepare(&mut h);
    wait_for_workers(&mut h);
    h
}

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Cut;
    h.run_plan();
    wait_until(h, |a| a.ui.cut.planning() || a.ui.cut.estimating());
}

#[test]
fn step_section_edits_the_active_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    assert!(has(&h, job::STEP_TITLE), "the step section shows");
    // Force goes to the active step only.
    type_into(&mut h, "Force", "21");
    assert_eq!(step(&s, 2).force, Some(21));
    assert_eq!(step(&s, 1).force, None);
    // The name, on Enter.
    type_into(&mut h, job::STEP_NAME, "Pen lines");
    assert_eq!(step(&s, 2).name, "Pen lines");
    // The note, once the field is left.
    h.get_by_label(job::STEP_NOTE).click();
    h.run_plan();
    h.get_by_label(job::STEP_NOTE).type_text("Put in the pen");
    h.run_plan();
    assert_eq!(step(&s, 2).note, "", "nothing sent while typing");
    h.get_by_label(job::STEP_NAME).click();
    h.run_plan();
    assert_eq!(step(&s, 2).note, "Put in the pen");
    // The colour swatches.
    h.get_by_role_and_label(Role::Button, "Step colour 5")
        .click();
    h.run_plan();
    assert_eq!(step(&s, 2).colour.0, 4);
    // Step 1 active: the section edits step 1, which has no pause row.
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    h.run_plan();
    assert!(!has(&h, job::PAUSE_BEFORE), "no pause on step 1");
    assert!(!has(&h, "Force (modified)"));
    type_into(&mut h, "Passes", "2");
    assert_eq!(step(&s, 1).passes, Some(2));
    assert_eq!(step(&s, 2).passes, None);
}

#[test]
fn a_heading_click_shows_the_step_section() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, _) = two_steps(&s);
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    exec(&s, "object.select", json!({ "ids": [a] }));
    let mut h = prepare(&dir, &s);
    assert!(!has(&h, job::STEP_TITLE), "the object inspector shows");
    h.get_by_role_and_label(
        Role::Button,
        &flatcraft::ui::objects::step_heading_name("Step 2"),
    )
    .click();
    h.run_plan();
    assert_eq!(active_step(&s), 2);
    assert!(has(&h, job::STEP_TITLE), "the step's settings show");
    assert!(has(&h, job::PAUSE_BEFORE), "of step 2");
}

#[test]
fn pen_hides_blade_only_settings() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    for label in [job::BLADE_SETTING, "Strategy", "Order", "Weeding"] {
        assert!(has(&h, label), "{label} shows for a blade");
    }
    // The blade setting of this step.
    h.get_by_label(job::BLADE_SETTING).click();
    h.run_plan();
    h.get_by_label(&job::blade_setting_choice(6)).click();
    h.run_plan();
    assert_eq!(step(&s, 2).blade_setting, Some(6));
    assert_eq!(step(&s, 1).blade_setting, None);
    // A pen: no blade setting, no cut order, no weeding.
    h.get_by_label(job::TOOL).click();
    h.run_plan();
    h.get_by_label("Pen").click();
    h.run_plan();
    assert_eq!(step(&s, 2).tool, Tool::Pen);
    for label in [job::BLADE_SETTING, "Strategy", "Order", "Weeding"] {
        assert!(!has(&h, label), "{label} is gone for a pen");
    }
    assert!(has(&h, "Force"), "a pen still has its force");
}

#[test]
fn pause_is_dimmed_with_a_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    // Nothing to do by hand: the pause can go.
    let row = h.get_by_label(job::PAUSE_BEFORE);
    assert!(!row.accesskit_node().is_disabled());
    row.click();
    h.run_plan();
    assert!(!step(&s, 2).pause_before);
    // A note asks a hand action: the pause is back on and dimmed.
    exec(
        &s,
        "steps.set",
        json!({ "id": 2, "note": "Peel the backing" }),
    );
    h.run_plan();
    assert!(step(&s, 2).pause_before);
    let row = h.get_by_label(job::PAUSE_BEFORE);
    assert!(row.accesskit_node().is_disabled(), "dimmed");
    assert_eq!(
        row.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "and on"
    );
    let why = exec(&s, "steps.list", json!({}))["steps"][1]["hand_action_reason"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(why.starts_with("This step needs you to "), "{why}");
    row.hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains(&why).is_some(),
        "the card says why: {why}"
    );
    // The last step keeps no mat for a next one: dimmed.
    h.hover_at(egui::pos2(700.0, 500.0));
    h.run_plan();
    let mat = h.get_by_label(job::MAT_STAYS);
    assert!(mat.accesskit_node().is_disabled(), "the last step");
    // On step 1 the mat switch writes the step, and has no pause.
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    h.run_plan();
    assert!(!has(&h, job::PAUSE_BEFORE));
    h.get_by_label(job::MAT_STAYS).click();
    h.run_plan();
    assert!(!step(&s, 1).mat_stays_loaded);
    assert!(step(&s, 2).mat_stays_loaded);
}

#[test]
fn one_step_job_panel_looks_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    import_square(&s);
    exec(&s, "object.select", json!({ "ids": [] }));
    let h = prepare(&dir, &s);
    for label in [
        job::STEP_TITLE,
        job::STEP_NAME,
        job::STEP_NOTE,
        job::TOOL,
        job::BLADE_SETTING,
        job::PAUSE_BEFORE,
        job::MAT_STAYS,
    ] {
        assert!(!has(&h, label), "{label} with one step");
    }
    for (_, title) in job::SECTIONS {
        assert!(has(&h, title), "{title}");
    }
}

#[test]
fn cut_picker_switches_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    let mut h = prepare(&dir, &s);
    to_cut(&mut h);
    wait_until(&mut h, |a| a.ui.cut.planning());
    let planned = |h: &AppHarness| -> Vec<u64> {
        let doc = s.lock().unwrap().doc().id();
        let (input, _) = app(h).ui.cut.planned(doc).expect("a plan");
        input.objects.iter().map(|o| o.id.0).collect()
    };
    assert_eq!(planned(&h), [a], "the plan of step 1");
    let label = flatcraft::ui::cut::step_pick_label("Step 1");
    let one = h.get_by_role_and_label(Role::Button, &label);
    assert_eq!(
        one.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.get_by_role_and_label(Role::Button, &flatcraft::ui::cut::step_pick_label("Step 2"))
        .click();
    h.run_plan();
    assert_eq!(active_step(&s), 2);
    wait_until(&mut h, |a| a.ui.cut.planning());
    assert_eq!(planned(&h), [b], "the plan of step 2");
    // Its settings in the Cut bar are step 2's.
    type_into(&mut h, "Force", "19");
    assert_eq!(step(&s, 2).force, Some(19));
    assert_eq!(step(&s, 1).force, None);
}

#[test]
fn cut_plan_keeps_the_canvas_whole() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = prepare(&dir, &s);
    to_cut(&mut h);
    wait_until(&mut h, |a| a.ui.cut.planning());
    // The plan of step 2 never takes the place of the whole document's
    // cut geometry, which the canvas draws.
    let g = {
        let g = s.lock().unwrap();
        g.current_cut_geometry()
    };
    let g = g.expect("Prepare built the document's cut geometry");
    for id in [a, b] {
        assert!(
            g.per_object
                .contains_key(&flatcraft_core::document::ObjectId(id)),
            "{id}"
        );
    }
}

#[test]
fn estimate_shows_per_step_and_total() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    // Step 2 cuts twice, so its time differs from step 1's.
    exec(&s, "steps.set", json!({ "id": 2, "passes": 2 }));
    let mut h = prepare(&dir, &s);
    to_cut(&mut h);
    wait_until(&mut h, |a| a.ui.cut.estimating() || a.ui.cut.planning());
    let est = |step: u32| {
        exec(&s, "job.preview", json!({ "step": step }))["estimate_s"]
            .as_f64()
            .unwrap()
    };
    let (e1, e2) = (est(1), est(2));
    let time = flatcraft::ui::simulate::time_text;
    let texts = painted_texts(&h);
    for t in [time(e1), time(e2), time(e1 + e2)] {
        assert!(texts.contains(&t), "{t} in {texts:?}");
    }
    assert!(has(&h, flatcraft::ui::cut::TOTAL_TIME));
}

#[test]
fn one_step_cut_panel_looks_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = prepare(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    wait_until(&mut h, |a| a.ui.cut.planning());
    assert!(
        h.query_by_label(&flatcraft::ui::cut::step_pick_label("Step 1"))
            .is_none()
    );
    assert!(!has(&h, flatcraft::ui::cut::TOTAL_TIME));
    assert!(!app(&h).ui.cut.estimating(), "no estimate worker");
}

#[test]
fn auto_bridges_in_another_step_say_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, b) = two_steps(&s);
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    exec(&s, "object.select", json!({ "ids": [b] }));
    let mut h = prepare(&dir, &s);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Auto bridges")
        .click();
    h.run_plan();
    for _ in 0..20 {
        h.run_plan();
    }
    let why = flatcraft_engine::steps::BRIDGE;
    assert!(
        painted_texts(&h).iter().any(|t| t.contains(why))
            || h.query_by_label_contains(why).is_some(),
        "{:?}",
        painted_texts(&h)
    );
    assert!(
        !painted_texts(&h)
            .iter()
            .any(|t| t == flatcraft::ui::offset_preview::WORKING),
        "no spinner"
    );
}

#[test]
fn a_text_projection_has_its_own_draw_as() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .set_fonts(flatcraft_import::text::testing::fixed_library());
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    let t = exec(
        &s,
        "object.text",
        json!({ "text": "Hi", "at": { "x": 30.0, "y": 40.0 } }),
    )["id"]
        .as_u64()
        .unwrap();
    exec(&s, "steps.add", json!({}));
    exec(&s, "object.project", json!({ "ids": [t], "step": 2 }));
    let p = s
        .lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.projection.is_some())
        .unwrap()
        .id
        .0;
    exec(&s, "steps.show", json!({ "id": 2, "active": true }));
    exec(&s, "object.select", json!({ "ids": [p] }));
    let mut h = prepare(&dir, &s);
    let row = h.get_by_label("Draw as");
    assert!(!row.accesskit_node().is_disabled(), "its own Draw as");
    row.click();
    h.run_plan();
    h.get_by_label("Centre line").click();
    h.run_plan();
    let draw = |id: u64| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .text
            .as_ref()
            .map(|t| t.draw)
    };
    assert_eq!(
        draw(p),
        Some(flatcraft_core::text::Draw::CentreLine),
        "the projection draws its centre line"
    );
    assert_eq!(
        draw(t),
        Some(flatcraft_core::text::Draw::Outline),
        "the original keeps its outline"
    );
}
