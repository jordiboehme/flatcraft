//! The settings of a step in the window: the Job panel edits the active
//! step (its name, colour, tool, note, pause and mat, and its material and
//! cut values), and the Cut workspace plans the active step, with a step
//! picker and the time of each step and of the whole job. With one step
//! both panels look as before.

use crate::common;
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
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h
}

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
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

/// A click on the button `label` whose press and release land in one
/// frame, as a quick click in a slow frame does.
fn quick_click(h: &mut AppHarness, label: &str) {
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::default(),
        });
    }
    h.run_plan();
}

#[test]
fn a_heading_click_keeps_the_typed_note_and_name() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    // Typed into step 2's note, never left with Tab or a click on the
    // panel: a quick click on step 1's heading (press and release in one
    // frame) takes the keyboard and shows step 1 at once.
    h.get_by_label(job::STEP_NOTE).click();
    h.run_plan();
    h.get_by_label(job::STEP_NOTE).type_text("Swap in the pen");
    h.run_plan();
    assert_eq!(step(&s, 2).note, "");
    quick_click(&mut h, &flatcraft::ui::objects::step_heading_name("Step 1"));
    assert_eq!(active_step(&s), 1);
    assert_eq!(step(&s, 2).note, "Swap in the pen", "saved to its step");
    assert_eq!(step(&s, 1).note, "", "not to the step shown now");
    // The name, alike.
    h.get_by_label(job::STEP_NAME).click();
    h.run_plan();
    h.get_by_label(job::STEP_NAME).type_text(" first");
    h.run_plan();
    quick_click(&mut h, &flatcraft::ui::objects::step_heading_name("Step 2"));
    assert_eq!(active_step(&s), 2);
    let name = step(&s, 1).name;
    assert!(name.contains("first") && name != "Step 1", "{name}");
    assert_eq!(step(&s, 2).name, "Step 2");
    // Another step shown while the note still has the keyboard (an agent's
    // steps.show): the text goes to the step it was typed for.
    h.get_by_label(job::STEP_NOTE).click();
    h.run_plan();
    h.get_by_label(job::STEP_NOTE).type_text(" now");
    h.run_plan();
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    h.run_plan();
    let note = step(&s, 2).note;
    assert!(note.contains("now"), "{note}");
    assert_eq!(step(&s, 1).note, "");
}

/// What the material gives the step without its own passes and blade
/// setting: the base its reset arrows put back.
fn material_default(s: &SharedSession, id: u32) -> flatcraft_materials::MaterialProfile {
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    let mut st = doc.job.step(StepId(id)).unwrap().clone();
    st.passes = None;
    st.blade_setting = None;
    g.resolve_step(doc, &st).unwrap()
}

/// Passes and the blade setting set by hand are a change against the
/// material: the dot, the reset arrow, and "From the material (N)" names
/// the material's own depth, not the one picked by hand.
#[test]
fn passes_and_blade_setting_by_hand_reset_to_the_material() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    let base = material_default(&s, 2);
    let passes = base.passes + 1;
    type_into(&mut h, "Passes", &passes.to_string());
    assert_eq!(step(&s, 2).passes, Some(passes));
    assert!(has(&h, "Passes (modified)"), "the change dot shows");
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Reset passes")
        .click();
    h.run_plan();
    assert_eq!(step(&s, 2).passes, None, "one click puts it back");
    assert_eq!(undo_len(&s), undo + 1);
    assert!(!has(&h, "Passes (modified)"));

    // A blade setting other than the material's.
    let depth = base.blade_depth.expect("the material names a depth");
    let n = if depth == 6 { 7 } else { 6 };
    h.get_by_label(job::BLADE_SETTING).click();
    h.run_plan();
    h.get_by_label(&job::blade_setting_choice(n)).click();
    h.run_plan();
    assert_eq!(step(&s, 2).blade_setting, Some(n));
    let modified = format!("{} (modified)", job::BLADE_SETTING);
    assert!(has(&h, &modified), "the change dot shows");
    h.get_by_label(&modified).click();
    h.run_plan();
    assert!(
        has(&h, &format!("From the material ({depth})")),
        "the list names the material's depth"
    );
    assert!(!has(&h, &format!("From the material ({n})")));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Reset blade setting")
        .click();
    h.run_plan();
    assert_eq!(step(&s, 2).blade_setting, None, "one click puts it back");
    assert_eq!(undo_len(&s), undo + 1);
    assert!(!has(&h, &modified));
}

#[test]
fn pen_dims_blade_only_settings() {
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
    // A pen: the blade setting, the cut order and the weeding stay in
    // place, dimmed.
    h.get_by_label(job::TOOL).click();
    h.run_plan();
    h.get_by_label("Pen").click();
    h.run_plan();
    assert_eq!(step(&s, 2).tool, Tool::Pen);
    for label in ["Order", "Weeding"] {
        assert!(has(&h, label), "{label} stays for a pen");
    }
    // The Weeding section opens to show its rows.
    h.get_by_label("Weeding").click();
    h.run_plan();
    for label in [job::BLADE_SETTING, "Strategy", "Weed box", "Weed lines"] {
        let node = h
            .query_all_by_label(label)
            .find(|n| n.accesskit_node().role() != Role::Label)
            .unwrap_or_else(|| panic!("{label} stays for a pen"));
        assert!(node.accesskit_node().is_disabled(), "{label} is dimmed");
    }
    // Their cards say why.
    h.query_all_by_label("Strategy")
        .find(|n| n.accesskit_node().role() != Role::Label)
        .unwrap()
        .hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains(flatcraft::ui::cut_bar::PEN_NO_ORDER)
            .is_some(),
        "the card says why"
    );
    h.query_all_by_label(job::BLADE_SETTING)
        .find(|n| n.accesskit_node().role() != Role::Label)
        .unwrap()
        .hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains(job::PEN_NO_BLADE).is_some(),
        "the card says why"
    );
    h.hover_at(egui::pos2(700.0, 500.0));
    h.run_plan();
    assert!(has(&h, "Force"), "a pen still has its force");
    assert!(!has(&h, "Force (modified)"), "that of a new pen step");
    // The Cut bar's Blade line stays too, dimmed.
    to_cut(&mut h);
    wait_for_workers(&mut h);
    let blade = h
        .query_all_by_label("Blade")
        .find(|n| n.accesskit_node().role() == Role::TextInput)
        .expect("the Blade line stays for a pen");
    assert!(blade.accesskit_node().is_disabled(), "dimmed");
}

/// A pen step without a pen of the list is compared with what a new one starts
/// with, not with the material, and its arrow puts that back.
#[test]
fn a_new_pen_step_has_no_changed_values() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    exec(&s, "steps.set", json!({ "id": 2, "tool": "pen" }));
    let mut h = prepare(&dir, &s);
    let changed = ["Force (modified)", "Speed (modified)"];
    assert!(changed.iter().all(|l| !has(&h, l)), "in Layout");
    to_cut(&mut h);
    assert!(changed.iter().all(|l| !has(&h, l)), "in Prepare");
    // The material's own force is a change for a pen.
    exec(&s, "job.set_overrides", json!({ "force": 15 }));
    to_layout(&mut h);
    h.run_plan();
    assert!(has(&h, "Force (modified)"));
    h.get_by_role_and_label(Role::Button, "Reset force").click();
    h.run_plan();
    assert_eq!(step(&s, 2).force, Some(10));
    assert!(changed.iter().all(|l| !has(&h, l)));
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
        job::BLADE_SETTING,
        job::PAUSE_BEFORE,
        job::MAT_STAYS,
    ] {
        assert!(!has(&h, label), "{label} with one step");
    }
    // The one row of a step that is there too.
    assert!(has(&h, job::TOOL));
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
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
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

#[test]
fn a_one_step_pen_plans_what_a_send_draws() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    exec(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let mut h = prepare(&dir, &s);
    to_cut(&mut h);
    wait_until(&mut h, |a| a.ui.cut.planning());
    let (doc, sent, whole) = {
        let g = s.lock().unwrap();
        let doc = &g.doc().document;
        let plotter = g.profiles.plotter(&doc.job.plotter_id).unwrap();
        let material = g.resolve_step(doc, doc.job.primary()).unwrap();
        (
            g.doc().id(),
            flatcraft_engine::job::JobInput::for_step(doc, StepId(1), plotter, &material),
            flatcraft_engine::job::JobInput::of(&g).unwrap(),
        )
    };
    assert_ne!(sent, whole, "a pen draws its lines as they are");
    let (planned, _) = app(&h).ui.cut.planned(doc).expect("a plan");
    assert!(planned == sent, "the preview is what a send draws");
}

fn mirrored(s: &SharedSession, id: u64) -> bool {
    s.lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.id.0 == id)
        .unwrap()
        .transform
        .mirror
}

#[test]
fn iron_on_in_one_step_asks_once_and_flips_that_step_only() {
    use flatcraft_core::document::Mirror;
    use flatcraft_engine::mirror::QUESTION;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    exec(
        &s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl", "step": 2 }),
    );
    // One question for the job, whichever step is shown.
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    let mut h = prepare(&dir, &s);
    to_cut(&mut h);
    wait_for_workers(&mut h);
    assert!(has(&h, QUESTION), "the job holds a step cut from the back");
    h.get_by_role_and_label(Role::Button, flatcraft::ui::cut_bar::MIRROR_USUAL)
        .click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.mirror,
        Some(Mirror::Layout)
    );
    assert!(!has(&h, QUESTION), "asked once");
    // Step 1 is cut as it is; step 2 is flipped. The document is not.
    let plan = |h: &mut AppHarness| {
        wait_for_workers(h);
        app(h).ui.cut.job().unwrap().cut_mirror
    };
    assert_eq!(plan(&mut h), None, "step 1 is not cut from the back");
    exec(&s, "steps.show", json!({ "id": 2, "active": true }));
    h.run_plan();
    assert_eq!(plan(&mut h), Some(Mirror::Layout));
    assert!(!mirrored(&s, a) && !mirrored(&s, b));
    // A pen step draws: it is never cut from the back.
    exec(&s, "job.set_mirror", json!({ "mirror": null }));
    exec(&s, "steps.set", json!({ "id": 2, "tool": "pen" }));
    h.run_plan();
    wait_for_workers(&mut h);
    assert!(!has(&h, QUESTION), "a pen draws");
}

/// The Send line as the Cut workspace shows it.
fn send_line(h: &mut AppHarness) -> String {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true);
    match flatcraft::ui::cut::send_gate(&app(h).ui.cut, &snap) {
        Ok(()) => "ready".to_string(),
        Err(why) => why.to_string(),
    }
}

/// The step of a build's input.
fn input_step(input: &flatcraft_engine::job::JobInput) -> u32 {
    input.job.primary().id.0
}

#[test]
fn estimates_plan_each_changed_step_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    to_cut(&mut h);
    wait_for_workers(&mut h);
    // Step 2 is active: the Cut workspace's own plan gives its time, so
    // the estimates plan step 1 alone.
    assert_eq!(app(&h).ui.cut.estimates.built(), 1);
    let texts = painted_texts(&h);
    assert!(!texts.iter().any(|t| t == "..."), "every time is there");
    // A change of step 2 leaves step 1's input as it was: its time stays.
    exec(&s, "job.set_overrides", json!({ "passes": 2, "step": 2 }));
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.cut.estimates.built(), 1, "step 1 kept");
    // A change of step 1 plans step 1 again, once.
    exec(&s, "job.set_overrides", json!({ "passes": 2, "step": 1 }));
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(app(&h).ui.cut.estimates.built(), 2);
    let est = |step: u32| {
        exec(&s, "job.preview", json!({ "step": step }))["estimate_s"]
            .as_f64()
            .unwrap()
    };
    let total = flatcraft::ui::simulate::time_text(est(1) + est(2));
    assert!(painted_texts(&h).contains(&total), "{total}");
}

#[test]
fn a_failed_step_stops_send_and_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    app_mut(&mut h).ui.cut.set_builder(|input| {
        if input_step(input) == 1 {
            Err(flatcraft_engine::job::BuildFailure::from(
                flatcraft_engine::CommandError::Failed("broken".into()),
            ))
        } else {
            flatcraft_engine::job::build_classified(input)
        }
    });
    to_cut(&mut h);
    wait_for_workers(&mut h);
    // Step 2, shown, is fine; step 1's plan failed: no Ready.
    assert_eq!(send_line(&mut h), flatcraft::ui::cut::STEP_PROBLEM);
    assert!(painted_texts(&h).contains(&flatcraft::ui::cut::FAILED_TIME.to_string()));
}

#[test]
fn an_empty_step_waits_for_the_others_before_it_says_nothing() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    exec(&s, "steps.add", json!({}));
    exec(&s, "steps.show", json!({ "id": 2, "active": true }));
    let mut h = prepare(&dir, &s);
    let open = Arc::new(AtomicBool::new(false));
    let gate = open.clone();
    app_mut(&mut h).ui.cut.set_builder(move |input| {
        while input_step(input) == 1 && !gate.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        flatcraft_engine::job::build_classified(input)
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    for _ in 0..3 {
        h.step();
    }
    // Step 2 has nothing to cut, step 1 is still planned: wait, do not
    // say there is nothing to send.
    assert!(app(&h).ui.cut.estimating());
    assert_eq!(send_line(&mut h), flatcraft::ui::cut::PLANNING_SEND);
    open.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    assert_eq!(send_line(&mut h), "ready", "step 1 has something to cut");
}

/// The material colour of step `id` as steps.list lists it.
fn listed_material_colour(s: &SharedSession, id: u32) -> Value {
    let list = exec(s, "steps.list", json!({}));
    list["steps"]
        .as_array()
        .expect("a list of steps")
        .iter()
        .find(|st| st["id"] == json!(id))
        .expect("the step")["material_colour"]
        .clone()
}

#[test]
fn layout_sets_a_steps_material_colour() {
    use flatcraft::ui::objects::material_colour_name;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    assert!(has(&h, job::STEP_TITLE), "step 2's section shows");
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, &material_colour_name("Red"))
        .click();
    h.run_plan();
    assert_eq!(listed_material_colour(&s, 2), json!("#D62828"));
    assert_eq!(listed_material_colour(&s, 1), Value::Null, "only step 2");
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let red_name = material_colour_name("Red");
    let red = h.get_by_role_and_label(Role::Button, &red_name);
    assert!(
        red.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True),
        "marked"
    );
    // None takes it off again, in one more step.
    h.get_by_role_and_label(Role::Button, &material_colour_name("None"))
        .click();
    h.run_plan();
    assert_eq!(listed_material_colour(&s, 2), Value::Null);
    assert_eq!(undo_len(&s), undo + 2);
    exec(&s, "edit.undo", json!({}));
    assert_eq!(listed_material_colour(&s, 2), json!("#D62828"));
    exec(&s, "edit.undo", json!({}));
    assert_eq!(step(&s, 2).material_colour, None, "Undo clears it");
}

#[test]
fn the_material_colour_row_has_cards_for_every_choice() {
    use flatcraft::ui::objects::{self, material_colour_name};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let mut choices: Vec<(String, &str)> = vec![(
        material_colour_name("None"),
        objects::MATERIAL_COLOUR_NONE_CARD,
    )];
    for name in flatcraft::ui::theme::MATERIAL_COLOUR_NAMES {
        choices.push((material_colour_name(name), objects::MATERIAL_COLOUR_CARD));
    }
    choices.push((
        objects::MATERIAL_COLOUR_OTHER.to_string(),
        objects::MATERIAL_COLOUR_OTHER_CARD,
    ));
    for (label, card) in &choices {
        let at = h.get_by_label(label).rect().center();
        h.hover_at(at);
        h.run_plan();
        assert!(
            h.query_by_label_contains(&flatcraft::ui::groups::full(card))
                .is_some(),
            "{label} has its card"
        );
        h.hover_at(egui::pos2(700.0, 900.0));
        h.run_plan();
    }
    // The row's label (painted, left of None) has the row card.
    let none = h.get_by_label(&material_colour_name("None")).rect();
    h.hover_at(egui::pos2(none.left() - 10.0, none.center().y));
    h.run_plan();
    assert!(
        h.query_by_label_contains(&flatcraft::ui::groups::full(objects::MATERIAL_COLOUR_CARD))
            .is_some()
    );
    for card in [
        objects::MATERIAL_COLOUR_CARD,
        objects::MATERIAL_COLOUR_NONE_CARD,
        objects::MATERIAL_COLOUR_OTHER_CARD,
    ] {
        assert!(!card.contains('\u{2014}'), "no em-dash: {card}");
    }
}

/// A colour kept aside by an open "Other colour..." picker is only ever
/// set on its own step, and only when that picker closes: a picker that
/// went away unseen (the active step changed, the row was hidden) never
/// writes it later. egui's picker cannot be opened in a test (its copy
/// button has no glyph in our fonts), so the colour is put where the
/// picker keeps it.
#[test]
fn a_kept_picker_colour_never_lands_on_another_step_or_later() {
    use flatcraft::ui::objects::{material_colour_key, material_colour_pending_id};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    let doc = s.lock().unwrap().doc().id();
    let colour: [u8; 3] = [0x12, 0x34, 0x56];
    let keep = |h: &mut AppHarness, step: u32| {
        let id = material_colour_pending_id(material_colour_key(doc, step));
        let pass = h.ctx.cumulative_pass_nr();
        h.ctx.data_mut(|d| d.insert_temp(id, (colour, pass)));
    };
    // Control: the picker of step 2 closes in the next frame, so its
    // colour is set on step 2, once.
    let undo = undo_len(&s);
    keep(&mut h, 2);
    h.run_plan();
    assert_eq!(listed_material_colour(&s, 2), json!("#123456"));
    assert_eq!(undo_len(&s), undo + 1);
    exec(&s, "edit.undo", json!({}));
    let undo = undo_len(&s);
    // (a) The active step changes without a click: step 1's row has a
    // picker of its own, and step 2's kept colour goes stale.
    keep(&mut h, 2);
    exec(&s, "steps.show", json!({ "id": 1, "active": true }));
    h.run_plan();
    exec(&s, "steps.show", json!({ "id": 2, "active": true }));
    h.run_plan();
    // (b) The row is hidden (Prepare, its Material list closed) and
    // comes back later.
    keep(&mut h, 2);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    to_layout(&mut h);
    h.run_plan();
    for id in [1, 2] {
        assert_eq!(listed_material_colour(&s, id), Value::Null, "step {id}");
    }
    assert_eq!(undo_len(&s), undo, "no undo step");
}

/// A click on a swatch closes the open picker of "Other colour..." in the
/// same frame: the swatch is the newer choice, so it wins over the colour
/// the picker kept aside, also when it is the colour the step has.
#[test]
fn a_swatch_click_wins_over_the_open_picker() {
    use flatcraft::ui::objects::{
        material_colour_key, material_colour_name, material_colour_pending_id,
    };
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let mut h = prepare(&dir, &s);
    let doc = s.lock().unwrap().doc().id();
    let picker = material_colour_pending_id(material_colour_key(doc, 2));
    for (name, want, steps) in [
        ("Red", json!("#D62828"), 1),
        ("Red", json!("#D62828"), 0),
        ("None", Value::Null, 1),
    ] {
        let undo = undo_len(&s);
        let at = h
            .get_by_role_and_label(Role::Button, &material_colour_name(name))
            .rect()
            .center();
        h.hover_at(at);
        h.step();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        h.input_mut().events.push(button(true));
        h.step();
        // The picker was open until now with another colour in it.
        let pass = h.ctx.cumulative_pass_nr();
        let colour: [u8; 3] = [0x12, 0x34, 0x56];
        h.ctx.data_mut(|d| d.insert_temp(picker, (colour, pass)));
        h.input_mut().events.push(button(false));
        h.step();
        h.run_plan();
        assert_eq!(listed_material_colour(&s, 2), want, "{name}");
        assert_eq!(undo_len(&s), undo + steps, "{name}");
    }
}

/// File Output with a second blade, "60° blade".
fn second_blade(s: &SharedSession) -> String {
    let mut g = s.lock().unwrap();
    let m = g.machines.list[0].id.clone();
    let new = flatcraft_engine::machine_tools::NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "60° blade".into(),
    };
    let sixty = g.add_tool(&m, new, None).unwrap();
    drop(g);
    exec(
        s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    sixty
}

#[test]
fn a_blade_without_a_cap_dims_the_blade_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let sixty = second_blade(&s);
    let mut h = prepare(&dir, &s);
    let off = |h: &AppHarness| {
        h.get_by_label(job::BLADE_SETTING)
            .accesskit_node()
            .is_disabled()
    };
    assert!(!off(&h), "the ratchet blade has a cap");
    exec(&s, "steps.set", json!({ "id": 2, "tool_id": sixty }));
    h.run_plan();
    assert!(off(&h));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.get_by_label(job::BLADE_SETTING).hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_by_label_contains(flatcraft_engine::materials::NO_NUMBERED_CAP)
            .is_some()
    );
}

/// A force typed for one blade and typed again, the same number, is said
/// for the blade of now; and nothing happens when it is that already.
#[test]
fn the_same_number_typed_again_is_for_the_blade_of_now() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let sixty = second_blade(&s);
    exec(&s, "steps.set", json!({ "id": 2, "force": 21 }));
    exec(&s, "steps.set", json!({ "id": 2, "tool_id": sixty }));
    let mut h = prepare(&dir, &s);
    for bar in [false, true] {
        exec(&s, "steps.set", json!({ "id": 2, "force": 21 }));
        s.lock().unwrap().doc_mut().document.job.steps[1].values_for = None;
        if bar {
            to_cut(&mut h);
        }
        h.run_plan();
        let undo = undo_len(&s);
        type_into(&mut h, "Force (modified)", "21");
        assert_eq!(
            step(&s, 2).values_for.as_deref(),
            Some(&*sixty),
            "bar: {bar}"
        );
        assert_eq!(undo_len(&s), undo + 1, "bar: {bar}");
        type_into(&mut h, "Force (modified)", "21");
        assert_eq!(undo_len(&s), undo + 1, "nothing left to say, bar: {bar}");
    }
}

/// A blade of another angle has a cap, and the material has no number for
/// it yet.
#[test]
fn a_cap_without_a_number_says_so() {
    const NONE: &str = "From the material (no number yet)";
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let sixty = second_blade(&s);
    {
        let mut g = s.lock().unwrap();
        let m = g.machines.list[0].id.clone();
        let on = flatcraft_engine::machine_tools::ToolChange::NumberedCap(true);
        g.change_tool(&m, &sixty, on).unwrap();
    }
    let mut h = prepare(&dir, &s);
    let shown = |h: &AppHarness| {
        let n = h.get_by_label(job::BLADE_SETTING);
        let n = n.accesskit_node();
        (n.is_disabled(), n.value().unwrap_or_default().to_string())
    };
    let first = shown(&h);
    assert!(!first.0 && first.1.starts_with("From the material (") && first.1 != NONE);
    exec(&s, "steps.set", json!({ "id": 2, "tool_id": sixty }));
    h.run_plan();
    assert_eq!(shown(&h), (false, NONE.to_string()));
}

/// The Tool choice is there with one step too, and nothing else of a step.
#[test]
fn one_step_can_be_drawn_with_a_pen() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    import_square(&s);
    exec(&s, "object.select", json!({ "ids": [] }));
    let mut h = prepare(&dir, &s);
    let shown = |h: &AppHarness| {
        let n = h.get_by_label(job::TOOL);
        n.accesskit_node().value().unwrap_or_default().to_string()
    };
    assert_eq!(shown(&h), "Blade");
    // Nothing about a step before: there is none.
    const CARD: &str = "What sits in the tool holder for this step. A blade cuts; a pen draws every line once, as it is.";
    h.get_by_label(job::TOOL).hover();
    h.run_plan();
    assert!(has(&h, CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let undo = undo_len(&s);
    h.get_by_label(job::TOOL).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Pen").click();
    h.run_plan();
    assert_eq!(step(&s, 1).tool, Tool::Pen);
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    assert_eq!(shown(&h), "Pen");
    assert!(!has(&h, job::STEP_TITLE) && !has(&h, job::PAUSE_BEFORE));
    exec(&s, "edit.undo", json!({}));
    h.run_plan();
    assert_eq!((step(&s, 1).tool, shown(&h)), (Tool::Blade, "Blade".into()));
}
