//! The Prepare canvas with several steps: each step's lines in its own
//! colour, the active step drawn on top, the other steps dimmed, hidden
//! steps neither drawn nor picked, and clicks, the box and Select all that
//! keep to the active step. With one step everything is drawn as before.

use crate::common;

use common::prepare::{drag, known_view, object_paths, screen_bounds, select, selection};
use common::{
    AppHarness, RunPlan, app, app_mut, click_at, harness, import_square, painted, session,
    to_layout, wait_for_workers,
};
use egui::{Color32, Modifiers, Pos2};
use flatcraft::ui::Workspace;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn exec(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn exec_agent(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(id, params, Origin::Agent)
        .unwrap()
}

/// Two overlapping 50 mm squares: `a` at 20-70 in step 1 and `b` at 45-95
/// (later in the document, so on top as objects go) in a new step 2.
/// Nothing selected; step 1 stays active.
fn two_steps(s: &SharedSession) -> (u64, u64) {
    let a = import_square(s);
    let b = import_square(s);
    exec(
        s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 25.0, "dy_mm": 25.0 }),
    );
    exec(s, "steps.add", json!({}));
    exec(s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    exec(s, "object.select", json!({ "ids": [] }));
    (a, b)
}

fn ready(dir: &tempfile::TempDir, s: SharedSession) -> AppHarness {
    let mut h = harness(dir, s, false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    // 1 mm is 2 points with the squares in view.
    known_view(&mut h, kurbo::Point::new(57.5, 57.5));
    wait_for_workers(&mut h);
    h
}

fn active_step(s: &SharedSession) -> u32 {
    s.lock().unwrap().doc().document.active_step().0
}

fn show(s: &SharedSession, params: Value) {
    exec(s, "steps.show", params);
}

/// The index in paint order and the stroke colour of the object's cut
/// line: the path that spans its box on screen.
fn line_of(h: &AppHarness, s: &SharedSession, id: u64) -> Option<(usize, Color32)> {
    let paths = object_paths(h, screen_bounds(h, s, id));
    let path = paths.first()?;
    let colour = match path.stroke.color {
        egui::epaint::ColorMode::Solid(c) => c,
        _ => return None,
    };
    let all = painted(h);
    let at = all
        .iter()
        .position(|p| matches!(p, egui::Shape::Path(q) if q == path))?;
    Some((at, colour))
}

fn step_colour(h: &AppHarness, i: usize) -> Color32 {
    app(h).tokens.step_colours[i]
}

fn first_colour(h: &AppHarness) -> Color32 {
    app(h).ui.prepare.canvas_drawn.cut_colour
}

fn dimmed(h: &AppHarness, c: Color32) -> Color32 {
    c.gamma_multiply(app(h).tokens.other_step_alpha)
}

fn mm(h: &AppHarness, x: f64, y: f64) -> Pos2 {
    app(h).ui.prepare.view.mm_to_screen(kurbo::Point::new(x, y))
}

#[test]
fn one_step_draws_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    exec(
        &s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 25.0, "dy_mm": 25.0 }),
    );
    exec(&s, "object.select", json!({ "ids": [] }));
    let mut h = ready(&dir, s.clone());
    // The cut colour of the mat, at full strength, in document order.
    let mat = app(&h).ui.prepare.canvas_drawn.cut_colour;
    let dark = app(&h).tokens.is_dark();
    let want = flatcraft_core::colour::cut_colour(s.lock().unwrap().prefs.mat_default(dark));
    assert_eq!(mat, Color32::from_rgb(want[0], want[1], want[2]));
    let (ia, ca) = line_of(&h, &s, a).expect("a drawn");
    let (ib, cb) = line_of(&h, &s, b).expect("b drawn");
    assert_eq!((ca, cb), (mat, mat));
    assert!(ia < ib, "document order");
    // Turning "All steps" on changes nothing with one step.
    // output: the painted shapes are drawn again on every frame
    let before = painted(&h);
    app_mut(&mut h).ui.prepare.all_steps_shown = true;
    h.run_plan();
    assert_eq!(painted(&h), before);
}

#[test]
fn step_colour_zero_is_the_cut_colour_and_new_steps_take_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    show(&s, json!({ "id": 2, "active": true }));
    let h = ready(&dir, s.clone());
    let (_, cb) = line_of(&h, &s, b).expect("b drawn");
    assert_eq!(cb, step_colour(&h, 1));
    let (_, ca) = line_of(&h, &s, a).expect("a drawn");
    assert_eq!(ca, dimmed(&h, first_colour(&h)));
}

#[test]
fn active_step_draws_on_top() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    // Step 1 active: a is drawn after b, though b is later in the
    // document.
    let (ia, ca) = line_of(&h, &s, a).unwrap();
    let (ib, cb) = line_of(&h, &s, b).unwrap();
    assert!(ia > ib, "the active step on top: {ia} {ib}");
    assert_eq!(ca, first_colour(&h));
    assert_eq!(cb, dimmed(&h, step_colour(&h, 1)));
    // Step 2 active: b on top, in its own colour.
    show(&s, json!({ "id": 2, "active": true }));
    h.run_plan();
    let (ia, _) = line_of(&h, &s, a).unwrap();
    let (ib, cb) = line_of(&h, &s, b).unwrap();
    assert!(ib > ia, "the active step on top: {ia} {ib}");
    assert_eq!(cb, step_colour(&h, 1));
}

#[test]
fn other_steps_are_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    let alpha = app(&h).tokens.other_step_alpha;
    assert!(alpha > 0.0 && alpha < 1.0, "{alpha}");
    assert_eq!(line_of(&h, &s, a).unwrap().1, first_colour(&h));
    assert_eq!(
        line_of(&h, &s, b).unwrap().1,
        dimmed(&h, step_colour(&h, 1))
    );
    // "All steps": undimmed, the active step still on top.
    app_mut(&mut h).ui.prepare.all_steps_shown = true;
    h.run_plan();
    let (ia, _) = line_of(&h, &s, a).unwrap();
    let (ib, cb) = line_of(&h, &s, b).unwrap();
    assert_eq!(cb, step_colour(&h, 1));
    assert!(ia > ib);
}

#[test]
fn hidden_steps_are_not_drawn_or_picked() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    // On b alone, away from a.
    let p = mm(&h, 85.0, 85.0);
    click_at(&mut h, p);
    assert_eq!(selection(&s), [b]);
    show(&s, json!({ "id": 1, "active": true }));
    select(&s, &[]);
    h.run_plan();
    // An agent hides step 2: no other edit, the same point.
    let rev = s.lock().unwrap().doc().revision();
    exec_agent(&s, "steps.show", json!({ "id": 2, "hidden": true }));
    assert_eq!(s.lock().unwrap().doc().revision(), rev);
    h.run_plan();
    assert!(line_of(&h, &s, b).is_none(), "a hidden step is not drawn");
    assert!(line_of(&h, &s, a).is_some());
    click_at(&mut h, p);
    assert!(selection(&s).is_empty(), "a hidden step is not picked");
    assert_eq!(active_step(&s), 1);
    // Hidden, but still cut.
    let state = exec(&s, "document.state", json!({}));
    let row = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == b)
        .unwrap()
        .clone();
    assert_eq!(row["cut_enabled"], true);
}

#[test]
fn click_prefers_the_active_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    // Where both squares lie: b is on top as objects go, but a is in the
    // active step.
    let p = mm(&h, 57.5, 57.5);
    click_at(&mut h, p);
    assert_eq!(selection(&s), [a]);
    assert_eq!(active_step(&s), 1);
    show(&s, json!({ "id": 2, "active": true }));
    select(&s, &[]);
    h.run_plan();
    click_at(&mut h, p);
    assert_eq!(selection(&s), [b]);
    assert_eq!(active_step(&s), 2);
}

#[test]
fn click_on_another_step_makes_it_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    assert_eq!(active_step(&s), 1);
    let undo = common::undo_len(&s);
    let p = mm(&h, 85.0, 85.0);
    click_at(&mut h, p);
    assert_eq!(selection(&s), [b]);
    assert_eq!(active_step(&s), 2);
    assert_eq!(common::undo_len(&s), undo, "a view change, no undo step");
    // Drawn on top now, undimmed.
    h.run_plan();
    assert_eq!(line_of(&h, &s, b).unwrap().1, step_colour(&h, 1));
}

#[test]
fn right_click_on_another_step_makes_it_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    let p = mm(&h, 85.0, 85.0);
    h.event(egui::Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(selection(&s), [b]);
    assert_eq!(active_step(&s), 2);
}

#[test]
fn shift_click_on_another_step_starts_a_new_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    select(&s, &[a]);
    h.run_plan();
    let p = mm(&h, 85.0, 85.0);
    h.event(egui::Event::ModifiersChanged(Modifiers::SHIFT));
    click_at(&mut h, p);
    h.event(egui::Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
    assert_eq!(selection(&s), [b], "the selection never spans steps");
    assert_eq!(active_step(&s), 2);
}

#[test]
fn dragging_a_selected_object_of_another_step_makes_it_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    // An agent selects b while step 1 is active.
    exec_agent(&s, "object.select", json!({ "ids": [b] }));
    h.run_plan();
    assert_eq!(active_step(&s), 1);
    let (from, to) = (mm(&h, 85.0, 85.0), mm(&h, 88.0, 85.0));
    drag(&mut h, from, to);
    wait_for_workers(&mut h);
    assert_eq!(selection(&s), [b]);
    assert_eq!(active_step(&s), 2);
}

#[test]
fn rubber_band_takes_the_active_step_only() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    // A box around both squares, from the empty mat.
    let (from, to) = (mm(&h, 10.0, 10.0), mm(&h, 105.0, 105.0));
    drag(&mut h, from, to);
    assert_eq!(selection(&s), [a]);
    show(&s, json!({ "id": 2, "active": true }));
    select(&s, &[]);
    h.run_plan();
    drag(&mut h, from, to);
    assert_eq!(selection(&s), [b]);
}

#[test]
fn select_all_takes_the_active_step_only() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    common::prepare::press(&mut h, Modifiers::COMMAND, egui::Key::A);
    wait_for_workers(&mut h);
    assert_eq!(selection(&s), [a]);
    show(&s, json!({ "id": 2, "active": true }));
    h.run_plan();
    common::prepare::press(&mut h, Modifiers::COMMAND, egui::Key::A);
    wait_for_workers(&mut h);
    assert_eq!(selection(&s), [b]);
}

#[test]
fn an_agents_steps_show_changes_the_drawn_active_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    let mut h = ready(&dir, s.clone());
    let (ia, _) = line_of(&h, &s, a).unwrap();
    let (ib, _) = line_of(&h, &s, b).unwrap();
    assert!(ia > ib);
    let rev = s.lock().unwrap().doc().revision();
    exec_agent(&s, "steps.show", json!({ "id": 2, "active": true }));
    assert_eq!(s.lock().unwrap().doc().revision(), rev, "no edit");
    h.run_plan();
    let (ia, _) = line_of(&h, &s, a).unwrap();
    let (ib, cb) = line_of(&h, &s, b).unwrap();
    assert!(ib > ia, "step 2 on top now");
    assert_eq!(cb, step_colour(&h, 1));
    assert_eq!(app(&h).ui.prepare.canvas_drawn.cut_colour, first_colour(&h));
}

#[test]
fn snap_targets_leave_out_hidden_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    show(&s, json!({ "id": 2, "hidden": true }));
    let mut h = ready(&dir, s.clone());
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let target = |id: u64| flatcraft::ui::canvas_snap::counts_as_target(snap.object(id).unwrap());
    assert!(target(a));
    assert!(!target(b), "a hidden step is no target");
    show(&s, json!({ "id": 2, "hidden": false }));
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let target = |id: u64| flatcraft::ui::canvas_snap::counts_as_target(snap.object(id).unwrap());
    assert!(target(b), "another visible step is a target");
}

#[test]
fn the_snapshot_lists_the_steps() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (a, b) = two_steps(&s);
    show(&s, json!({ "id": 2, "hidden": true }));
    let mut h = ready(&dir, s.clone());
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(snap.steps.len(), 2);
    let (one, two) = (&snap.steps[0], &snap.steps[1]);
    assert_eq!((one.id, one.colour, one.objects), (1, 0, 1));
    assert_eq!((two.id, two.colour, two.objects), (2, 1, 1));
    assert!(one.active && !one.hidden);
    assert!(!two.active && two.hidden);
    assert!(two.pause_before, "a new step pauses before it");
    assert_eq!(two.tool, flatcraft_core::document::Tool::Blade);
    assert_eq!(snap.step_of(a).map(|r| r.id), Some(1));
    assert_eq!(snap.step_of(b).map(|r| r.id), Some(2));
    assert_eq!(snap.object(b).unwrap().step, 2);
    assert_eq!(snap.object(b).unwrap().projection, None);
    assert!(!snap.all_steps_shown);
}

#[test]
fn selecting_a_source_outlines_its_projection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    exec(&s, "steps.add", json!({}));
    exec(&s, "object.project", json!({ "ids": [a], "step": 2 }));
    let p = exec(&s, "document.state", json!({}))["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| !o["projection"].is_null())
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    exec(&s, "object.select", json!({ "ids": [] }));
    let mut h = ready(&dir, s.clone());
    let faint = |h: &AppHarness| app(h).ui.prepare.related_outlined.clone();
    assert!(faint(&h).is_empty());
    select(&s, &[a]);
    h.run_plan();
    assert_eq!(faint(&h), vec![p], "the source outlines its projection");
    select(&s, &[p]);
    h.run_plan();
    assert_eq!(faint(&h), vec![a], "and the reverse");
    // Not in a hidden step.
    select(&s, &[a]);
    show(&s, json!({ "id": 2, "hidden": true }));
    h.run_plan();
    assert!(faint(&h).is_empty());
}

#[test]
fn cut_preview_draws_each_step_in_its_colour() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, _) = two_steps(&s);
    show(&s, json!({ "id": 2, "active": true }));
    let mut h = ready(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    wait_for_workers(&mut h);
    h.run_plan();
    let colours: Vec<Color32> = painted(&h)
        .into_iter()
        .filter_map(|p| match p {
            egui::Shape::Path(q) if q.points.len() > 3 => match q.stroke.color {
                egui::epaint::ColorMode::Solid(c) => Some(c),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let two = step_colour(&h, 1);
    let one = first_colour(&h);
    let last_one = colours.iter().rposition(|c| *c == one);
    let last_two = colours.iter().rposition(|c| *c == two);
    assert!(last_one.is_some(), "step 1 in its colour: {colours:?}");
    let last_two = last_two.expect("step 2 in its colour");
    assert!(last_two > last_one.unwrap(), "the active step on top");
}
