//! The Objects list with several steps: a coloured heading per step in
//! cut order with its objects under it, like layers in other apps. A
//! click on a heading makes its step active, its eye hides it, its menu
//! renames, recolours, adds and removes steps, and a heading or rows
//! dragged onto a heading change the cut order or the step. With one step
//! the list looks as before.

use crate::common;
use common::RunPlan;

use common::prepare::press;
use common::*;
use egui::accesskit::Role;
use egui::{Modifiers, Pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::objects;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn exec(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn active_step(s: &SharedSession) -> u32 {
    s.lock().unwrap().doc().document.active_step().0
}

/// The step ids in cut order.
fn step_ids(s: &SharedSession) -> Vec<u32> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .job
        .steps
        .iter()
        .map(|st| st.id.0)
        .collect()
}

fn step_of(s: &SharedSession, id: u64) -> u32 {
    let st = exec(s, "document.state", json!({}));
    st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()["step"]
        .as_u64()
        .unwrap() as u32
}

fn hidden(s: &SharedSession, step: u32) -> bool {
    s.lock()
        .unwrap()
        .doc()
        .document
        .step_view
        .hidden
        .contains(&flatcraft_core::document::StepId(step))
}

fn selection(s: &SharedSession) -> Vec<u64> {
    s.lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect()
}

fn rename(s: &SharedSession, id: u64, name: &str) {
    exec(s, "object.rename", json!({ "id": id, "name": name }));
}

/// "one" and "two" in step 1, "three" in step 2. Nothing selected, step 1
/// active.
fn scene(s: &SharedSession) -> [u64; 3] {
    let ids = [import_square(s), import_square(s), import_square(s)];
    for (id, name) in ids.iter().zip(["one", "two", "three"]) {
        rename(s, *id, name);
    }
    exec(s, "steps.add", json!({}));
    exec(s, "object.set_step", json!({ "ids": [ids[2]], "step": 2 }));
    exec(s, "object.select", json!({ "ids": [] }));
    ids
}

fn ready(dir: &tempfile::TempDir, s: SharedSession) -> AppHarness {
    let mut h = harness(dir, s, false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h
}

fn heading(name: &str) -> String {
    objects::step_heading_name(name)
}

fn heading_rect(h: &AppHarness, name: &str) -> egui::Rect {
    h.get_by_role_and_label(Role::Button, &heading(name)).rect()
}

fn row_rect(h: &AppHarness, name: &str) -> egui::Rect {
    h.get_by_role_and_label(Role::Button, name).rect()
}

fn has_heading(h: &AppHarness) -> bool {
    h.query_by_label_contains(&heading("")).is_some()
}

/// Presses at `from`, moves to `to` in steps and lets go.
fn drag(h: &mut AppHarness, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + (to - from) * t);
        h.run_plan();
    }
    h.drop_at(to);
    h.run_plan();
    h.run_plan();
}

/// A double-click at `at` (see `common::double_click_at`).
fn double_click(h: &mut AppHarness, at: Pos2) {
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    for _ in 0..8 {
        h.step();
    }
    double_click_at(h, at);
}

/// Opens the heading's menu and clicks the item `item`.
fn heading_menu(h: &mut AppHarness, name: &str, item: &str) {
    h.get_by_role_and_label(Role::Button, &heading(name))
        .click_secondary();
    h.run_plan();
    h.get_by_label(item).click();
    h.run_plan();
}

#[test]
fn one_step_shows_no_heading() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    rename(&s, a, "one");
    let mut h = ready(&dir, s.clone());
    assert!(h.query_by_role_and_label(Role::Button, "one").is_some());
    assert!(!has_heading(&h), "no step heading with one step");
    // The row sits where it sat before: right under the filter field.
    let filter = h.get_by_label(objects::FILTER_NAME).rect();
    let row = row_rect(&h, "one");
    assert!(row.top() - filter.bottom() < 12.0, "{row:?} {filter:?}");
    // The Add step button is there, to make the second step.
    assert!(h.query_by_label(objects::ADD_STEP).is_some());
    h.run_plan();
}

#[test]
fn two_steps_show_headings_in_cut_order() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    let (h1, h2) = (heading_rect(&h, "Step 1"), heading_rect(&h, "Step 2"));
    assert!(h1.top() < h2.top());
    // Each step's objects under its heading.
    for name in ["one", "two"] {
        let r = row_rect(&h, name);
        assert!(r.top() >= h1.bottom() - 1.0 && r.bottom() <= h2.top() + 1.0);
    }
    assert!(row_rect(&h, "three").top() >= h2.bottom() - 1.0);
    // The heading names the step's colour, its tool and its count.
    let label = heading("Step 1");
    let node = h.get_by_role_and_label(Role::Button, &label);
    assert_eq!(
        node.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True),
        "active"
    );
    assert_eq!(h.query_all_by_label("Blade").count(), 2, "both cut");
    // A new cut order moves the headings.
    exec(&s, "steps.move", json!({ "id": 2, "index": 0 }));
    h.run_plan();
    assert!(heading_rect(&h, "Step 2").top() < heading_rect(&h, "Step 1").top());
    // Folded, a step hides its rows.
    h.get_by_label("Fold step Step 1").click();
    h.run_plan();
    assert!(h.query_by_role_and_label(Role::Button, "one").is_none());
    assert!(h.query_by_role_and_label(Role::Button, "three").is_some());
}

/// Whether a square of the colour D62828 is painted inside `rect`.
fn red_square(h: &AppHarness, rect: egui::Rect) -> Option<egui::Rect> {
    let red = egui::Color32::from_rgb(0xD6, 0x28, 0x28);
    painted(h).into_iter().find_map(|s| match s {
        egui::Shape::Rect(r) if r.fill == red && rect.contains_rect(r.rect) => Some(r.rect),
        _ => None,
    })
}

/// Where the text `text` is painted inside `rect`.
fn text_left(h: &AppHarness, rect: egui::Rect, text: &str) -> f32 {
    painted(h)
        .into_iter()
        .find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text && rect.contains(t.pos) => {
                Some(t.pos.x)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{text} is not painted"))
}

#[test]
fn a_step_heading_shows_its_sheet_colour() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    let (one, two) = (heading_rect(&h, "Step 1"), heading_rect(&h, "Step 2"));
    let before = [text_left(&h, one, "Step 1"), text_left(&h, two, "Step 2")];
    assert!(red_square(&h, one).is_none() && red_square(&h, two).is_none());
    exec(
        &s,
        "steps.set",
        json!({ "id": 2, "material_colour": "#D62828" }),
    );
    h.run_plan();
    let square = red_square(&h, two).expect("the swatch of step 2");
    assert!(red_square(&h, one).is_none(), "step 1 has no colour");
    assert!(square.right() < text_left(&h, two, "Step 2"));
    assert_eq!(text_left(&h, one, "Step 1"), before[0], "nothing moves");
    assert_eq!(
        text_left(&h, two, "Step 2"),
        before[1],
        "in the dot's place"
    );
    h.get_by_role_and_label(Role::Image, "Material colour: red");
    // The swatch is part of its row: a click on it makes the step active.
    click_at(&mut h, square.center());
    h.run_plan();
    assert_eq!(active_step(&s), 2);
}

/// The card of the square is about its colour, and the heading's own card
/// stays away meanwhile.
#[test]
fn the_square_of_a_heading_has_its_card() {
    use flatcraft::ui::jobs::panel::SWATCH_CARD;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let red = json!({ "id": 2, "material_colour": "#D62828" });
    exec(&s, "steps.set", red);
    let mut h = ready(&dir, s);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let square = red_square(&h, heading_rect(&h, "Step 2")).unwrap();
    h.hover_at(square.center());
    h.run_plan();
    h.run_plan();
    h.get_by_label_contains(SWATCH_CARD);
    assert!(
        h.query_by_label_contains(&flatcraft::ui::groups::full(objects::STEP_HEADING_CARD))
            .is_none()
    );
    h.hover_at(square.center() + egui::vec2(20.0, 0.0));
    h.run_plan();
    h.run_plan();
    h.get_by_label_contains(&flatcraft::ui::groups::full(objects::STEP_HEADING_CARD));
    assert!(h.query_by_label_contains(SWATCH_CARD).is_none());
}

#[test]
fn click_heading_makes_it_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, &heading("Step 2"))
        .click();
    h.run_plan();
    assert_eq!(active_step(&s), 2);
    assert_eq!(undo_len(&s), undo, "a view change, no undo step");
    // A click on the active heading again shows all steps undimmed, and
    // one more dims them again.
    assert!(!app(&h).ui.prepare.all_steps_shown);
    let at = heading_rect(&h, "Step 2").center();
    click_at(&mut h, at);
    assert!(app(&h).ui.prepare.all_steps_shown);
    click_at(&mut h, at);
    assert!(!app(&h).ui.prepare.all_steps_shown);
}

#[test]
fn a_row_of_another_step_makes_it_active_and_replaces_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [one, _, three] = scene(&s);
    exec(&s, "object.select", json!({ "ids": [one] }));
    let mut h = ready(&dir, s.clone());
    // Cmd+click would add a row of the same step; of another step it
    // starts a new selection there.
    let at = row_rect(&h, "three").center();
    h.hover_at(at);
    h.run_plan();
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::COMMAND,
    });
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::COMMAND,
    });
    h.run_plan();
    assert_eq!(selection(&s), vec![three]);
    assert_eq!(active_step(&s), 2);
}

#[test]
fn add_step_adds_after_the_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    h.get_by_label(objects::ADD_STEP).click();
    h.run_plan();
    // Step 3 goes between step 1 (active) and step 2, and is active.
    assert_eq!(step_ids(&s), vec![1, 3, 2]);
    assert_eq!(active_step(&s), 3);
    // One undo step: the add (the active step is a view setting).
    exec(&s, "edit.undo", json!({}));
    assert_eq!(step_ids(&s), vec![1, 2]);
    // The heading menu adds one after its own step.
    h.run_plan();
    heading_menu(&mut h, "Step 2", "Add step after");
    assert_eq!(step_ids(&s), vec![1, 2, 3]);
    assert_eq!(active_step(&s), 3);
}

#[test]
fn add_step_is_dimmed_at_nine_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for _ in 0..8 {
        exec(&s, "steps.add", json!({}));
    }
    let mut h = ready(&dir, s.clone());
    h.run_plan();
    assert!(common::prepare::disabled(&h, objects::ADD_STEP));
}

#[test]
fn remove_asks_when_the_step_has_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [one, two, three] = scene(&s);
    exec(&s, "object.set_step", json!({ "ids": [two], "step": 2 }));
    // An empty step goes at once.
    exec(&s, "steps.add", json!({ "after": 2 }));
    let mut h = ready(&dir, s.clone());
    heading_menu(&mut h, "Step 3", "Remove step");
    assert_eq!(step_ids(&s), vec![1, 2]);
    // A step with objects asks first.
    h.run_plan();
    heading_menu(&mut h, "Step 2", "Remove step");
    assert!(
        h.query_by_label("Remove Step 2 with 2 objects?").is_some(),
        "the question"
    );
    assert!(h.query_by_label("Delete them too").is_some());
    h.get_by_label("Cancel").click();
    h.run_plan();
    assert_eq!(step_ids(&s), vec![1, 2]);
    heading_menu(&mut h, "Step 2", "Remove step");
    h.get_by_label("Move them to Step 1").click();
    h.run_plan();
    assert_eq!(step_ids(&s), vec![1]);
    for id in [one, two, three] {
        assert_eq!(step_of(&s, id), 1);
    }
    // Delete them too.
    exec(&s, "edit.undo", json!({}));
    h.run_plan();
    heading_menu(&mut h, "Step 2", "Remove step");
    h.get_by_label("Delete them too").click();
    h.run_plan();
    assert_eq!(step_ids(&s), vec![1]);
    let left = s.lock().unwrap().doc().document.objects.len();
    assert_eq!(left, 1);
}

#[test]
fn eye_hides_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    let undo = undo_len(&s);
    h.get_by_label("Hide step Step 2").click();
    h.run_plan();
    assert!(hidden(&s, 2));
    assert_eq!(undo_len(&s), undo);
    h.get_by_label("Show step Step 2").click();
    h.run_plan();
    assert!(!hidden(&s, 2));
}

#[test]
fn alt_2_activates_step_2() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    press(&mut h, Modifiers::ALT, egui::Key::Num2);
    assert_eq!(active_step(&s), 2);
    press(&mut h, Modifiers::ALT, egui::Key::Num1);
    assert_eq!(active_step(&s), 1);
    // No step 5: nothing happens.
    press(&mut h, Modifiers::ALT, egui::Key::Num5);
    assert_eq!(active_step(&s), 1);
    // Alt+0 shows all steps undimmed, and dims them again.
    press(&mut h, Modifiers::ALT, egui::Key::Num0);
    assert!(app(&h).ui.prepare.all_steps_shown);
    press(&mut h, Modifiers::ALT, egui::Key::Num0);
    assert!(!app(&h).ui.prepare.all_steps_shown);
    // The Shortcuts page lists them.
    let rows: Vec<_> = flatcraft::ui::help::SHORTCUTS
        .iter()
        .filter(|r| r.modifiers == Modifiers::ALT)
        .filter_map(|r| r.key())
        .collect();
    assert!(rows.contains(&egui::Key::Num2) && rows.contains(&egui::Key::Num0));
}

#[test]
fn projection_rows_show_the_link_mark() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [one, ..] = scene(&s);
    exec(&s, "object.project", json!({ "ids": [one], "step": 2 }));
    exec(&s, "object.select", json!({ "ids": [] }));
    let h = ready(&dir, s.clone());
    assert!(
        h.query_by_label("Projection from Step 1").is_some(),
        "the link mark names the original's step"
    );
}

#[test]
fn drag_a_heading_changes_the_cut_order() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    exec(&s, "steps.add", json!({ "after": 2 }));
    let mut h = ready(&dir, s.clone());
    // Step 1 onto the lower half of step 3: last.
    let (from, to) = (
        heading_rect(&h, "Step 1").center(),
        heading_rect(&h, "Step 3").center() + egui::vec2(0.0, 6.0),
    );
    drag(&mut h, from, to);
    assert_eq!(step_ids(&s), vec![2, 3, 1]);
    // Step 1 onto the upper half of step 2: first again.
    let (from, to) = (
        heading_rect(&h, "Step 1").center(),
        heading_rect(&h, "Step 2").center() - egui::vec2(0.0, 6.0),
    );
    drag(&mut h, from, to);
    assert_eq!(step_ids(&s), vec![1, 2, 3]);
}

#[test]
fn rows_dropped_on_a_heading_move_into_its_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [one, two, three] = scene(&s);
    exec(&s, "object.select", json!({ "ids": [one, two] }));
    let mut h = ready(&dir, s.clone());
    let (from, to) = (
        row_rect(&h, "one").center(),
        heading_rect(&h, "Step 2").center(),
    );
    drag(&mut h, from, to);
    // The whole selection went, and it is still selected in its step.
    assert_eq!(step_of(&s, one), 2);
    assert_eq!(step_of(&s, two), 2);
    assert_eq!(step_of(&s, three), 2);
    assert_eq!(active_step(&s), 2);
    let mut sel = selection(&s);
    sel.sort();
    assert_eq!(sel, vec![one, two]);
}

#[test]
fn double_click_renames_the_step_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [one, ..] = scene(&s);
    exec(&s, "object.select", json!({ "ids": [one] }));
    let mut h = ready(&dir, s.clone());
    let at = heading_rect(&h, "Step 2").center();
    double_click(&mut h, at);
    h.run_plan();
    let field = objects::STEP_NAME_FIELD;
    h.get_by_label(field).type_text("Pen lines");
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    let name = s.lock().unwrap().doc().document.job.steps[1].name.clone();
    assert!(name.ends_with("Pen lines"), "{name}");
    // Escape leaves the field and keeps the old name (and the selection).
    let new_name = name.clone();
    let at = heading_rect(&h, &new_name).center();
    double_click(&mut h, at);
    h.run_plan();
    h.get_by_label(field).type_text("x");
    h.run_plan();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.job.steps[1].name, name);
    assert!(h.query_by_label(field).is_none());
    assert_eq!(selection(&s), vec![one]);
}

#[test]
fn heading_menu_recolours_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    heading_menu(&mut h, "Step 2", "Colour 5");
    let colour = s.lock().unwrap().doc().document.job.steps[1].colour.0;
    assert_eq!(colour, 4);
}

#[test]
fn alt_digit_counts_by_the_key_place() {
    // On a German Mac Option+5 types "[": egui names the key OpenBracket
    // and gives the digit as its physical key.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for _ in 0..4 {
        exec(&s, "steps.add", json!({}));
    }
    let five = step_ids(&s)[4];
    let mut h = ready(&dir, s.clone());
    h.event(egui::Event::Key {
        key: egui::Key::OpenBracket,
        physical_key: Some(egui::Key::Num5),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::ALT,
    });
    h.run_plan();
    assert_eq!(active_step(&s), five);
}

#[test]
fn double_click_on_the_active_heading_leaves_all_steps_alone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    scene(&s);
    let mut h = ready(&dir, s.clone());
    assert_eq!(active_step(&s), 1);
    let at = heading_rect(&h, "Step 1").center();
    double_click(&mut h, at);
    h.run_plan();
    assert!(!app(&h).ui.prepare.all_steps_shown);
    assert!(
        h.query_by_label(objects::STEP_NAME_FIELD).is_some(),
        "renaming"
    );
}
